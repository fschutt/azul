//! Rows of the registry, all read from one state of the database.
//!
//! Example: somebody asks for the links of a folder. Whether he may see them and the links themselves come from the
//! same state. If the first look were at one state and the second at the next, a person who was taken out in between
//! would still get the newest list.

use std::time::Duration;

use azlin_regbase::LeaderTime;
use azlin_registry::check::{may, May, Whether, Yes};
use azlin_registry::dispatch::Checks;
use azlin_registry::{RegistryRead, StoreError};

use super::super::db::{MetaDb, MetaError};
use super::super::sm::StateMachine;
use super::checks::Follows;
use super::SqlRegistry;
use crate::s3d::{Node, NodeError};

/// How long a server waits until it has read as far as the leader. A client waits meanwhile.
const CATCH_UP: Duration = Duration::from_secs(5);

/// What came of a look at rows that only some people may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Looked<T> {
    /// He may, and this is what the rows say. The right and the rows come from one state.
    Rows(Yes, T),
    MayNot(May),
}

/// Looks up whether somebody may do something and reads with `rows` when he may, both from one state of this server's
/// copy.
///
/// # Errors
/// The database did not answer in time, or is damaged. That is neither a yes nor a no.
pub async fn look_as<T: Send + 'static>(
    sm: &StateMachine,
    whether: Whether,
    now: LeaderTime,
    rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
) -> Result<Looked<T>, MetaError> {
    look_as_with(sm, whether, now, move |view, _| rows(view)).await
}

/// The same, with the teams and the member lists that this server has in its memory. Without them each question about a
/// list would read all of its entries again.
///
/// # Errors
/// See [`look_as`].
pub async fn look_as_with<T: Send + 'static>(
    sm: &StateMachine,
    whether: Whether,
    now: LeaderTime,
    rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
) -> Result<Looked<T>, MetaError> {
    look_with(sm, move |view, checks| {
        match may(view, checks.teams, &whether, now)? {
            May::Yes(yes) => Ok(Looked::Rows(yes, rows(view, checks)?)),
            no @ (May::Never
            | May::Smaller
            | May::Ended
            | May::Behind
            | May::Expired
            | May::Revoked(_)) => Ok(Looked::MayNot(no)),
        }
    })
    .await
}

/// How far this server has applied the log. The leader is asked for this.
pub fn applied(node: &Node) -> Result<u64, NodeError> {
    let raft = node.raft.handle();
    let raft = raft.ok_or_else(|| NodeError::Unavailable("the log is being started".into()))?;
    let last = raft.metrics().borrow().last_applied;
    Ok(last.map_or(0, |id| id.index))
}

/// Waits until this server has applied everything that the leader has applied now. After that it knows who was let in or
/// taken out up to this moment.
///
/// # Errors
/// Nobody leads the group now, or this server is too far behind.
pub async fn catch_up(node: &Node) -> Result<(), NodeError> {
    let leader = node.at_leader("/rpc/registry/applied", &(), || async { applied(node) });
    let to = leader.await?;
    let raft = node.raft.handle();
    let raft = raft.ok_or_else(|| NodeError::Unavailable("the log is being started".into()))?;
    let wait = raft.wait(Some(CATCH_UP));
    let there = wait.applied_index_at_least(Some(to), "the rows that the leader has");
    there.await.map(drop).map_err(|why| {
        NodeError::Unavailable(format!(
            "this server has not read as far as the leader: {why}"
        ))
    })
}

/// Reads with `rows` from one state of this server's copy.
///
/// # Errors
/// The database did not answer in time, is damaged, or belongs to another root key than this server. That is never "there is
/// no such row".
pub async fn look<T: Send + 'static>(
    sm: &StateMachine,
    rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, MetaError> {
    look_with(sm, move |view, _| rows(view)).await
}

/// The same, with the teams and the member lists that this server has in its memory.
///
/// # Errors
/// See [`look`].
pub async fn look_with<T: Send + 'static>(
    sm: &StateMachine,
    rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, MetaError> {
    sm.read(move |db| in_one_state(db, |view| rows(view, &db.checker.checks())))
        .await
}

/// Whose signed maps this server's copy of the registry takes.
///
/// # Errors
/// The database did not answer in time, or is damaged.
pub async fn follows(sm: &StateMachine) -> Result<Follows, MetaError> {
    let read = sm.read(|db| {
        let registry = SqlRegistry::new(&db.conn);
        db.checker
            .follows(&registry)
            .map_err(|error| registry.why(error))
    });
    read.await
}

/// The same on a connection that has begun a transaction.
pub(super) fn in_one_state<T>(
    db: &MetaDb,
    rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError>,
) -> Result<T, MetaError> {
    if db.conn.is_autocommit() {
        // each question would then see a state of its own
        return Err(MetaError::Unread(
            "the read of the registry has no transaction".into(),
        ));
    }
    let registry = SqlRegistry::new(&db.conn);
    let follows = db.checker.follows(&registry);
    match follows.map_err(|error| registry.why(error))? {
        Follows::Ours | Follows::NobodyYet => {}
        Follows::Another { theirs, ours } => {
            return Err(MetaError::Unread(format!(
                "the metadata group follows the root key {}, and this server {}",
                theirs.root, ours.root
            )));
        }
    }
    rows(&registry).map_err(|error| registry.why(error))
}
