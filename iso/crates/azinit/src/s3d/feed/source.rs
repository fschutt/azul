//! Where the feed reads: the copy of the metadata that this server has.
//!
//! Every server of the group has one, so a device can watch at any of them, and the one that leads the group has no
//! more to do than the others. A copy that has not heard from the others for a while says so ([`Source::copy`]).
//! Otherwise a device at a server that is cut off would hear "I am alive" for hours, and never that a file
//! has changed.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use azlin_regbase::{AccountId, LogIndex, SpaceId};
use azlin_wire::ids::HeadNumber;
use openraft::LogId;

use super::rows::{self, Page, Round, Since, Wanted};
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::meta::registry::look;
use crate::s3d::meta::StateMachine;
use crate::s3d::raft::{OwnCopy, RaftNode};
use crate::s3d::NodeError;

/// An answer that is on its way.
pub type Coming<T> = Pin<Box<dyn Future<Output = Result<T, NodeError>> + Send>>;

/// What the feed asks. Each question is answered from one state of the database.
pub trait Source: Send + Sync + 'static {
    /// Whether this copy moves with the others.
    fn copy(&self) -> OwnCopy;

    /// What has happened since the last round.
    fn round(&self, since: Since) -> Coming<Round>;

    /// What happened in these scopes, one page for each of them.
    fn pages(&self, wanted: Vec<Wanted>) -> Coming<Vec<Page>>;

    /// See [`rows::heads`].
    fn heads(
        &self,
        spaces: Vec<(AccountId, SpaceId)>,
    ) -> Coming<Vec<(SpaceId, Option<HeadNumber>)>>;
}

/// The node's own copy.
pub struct NodeSource {
    sm: StateMachine,
    raft: Arc<RaftNode>,
}

impl NodeSource {
    #[must_use]
    pub fn new(sm: StateMachine, raft: Arc<RaftNode>) -> NodeSource {
        NodeSource { sm, raft }
    }

    fn read<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&MetaDb) -> Result<T, MetaError> + Send + 'static,
    ) -> Coming<T> {
        let sm = self.sm.clone();
        Box::pin(async move {
            let read = sm.read(ask).await;
            read.map_err(unread)
        })
    }
}

fn unread(why: MetaError) -> NodeError {
    NodeError::Internal(format!("the feed: {why}"))
}

/// The last entry in this state of the database. It is written in the transaction of the entry itself, so no row is
/// newer than it.
fn applied(db: &MetaDb) -> Result<LogIndex, MetaError> {
    let Some(bytes) = db.meta_get("last_applied")? else {
        return Ok(LogIndex::ZERO);
    };
    let last: Option<LogId<u64>> =
        postcard::from_bytes(&bytes).map_err(|why| MetaError::Encoding(why.to_string()))?;
    Ok(last.map_or(LogIndex::ZERO, |last| LogIndex::new(last.index)))
}

impl Source for NodeSource {
    fn copy(&self) -> OwnCopy {
        self.raft.own_copy()
    }

    fn round(&self, since: Since) -> Coming<Round> {
        self.read(move |db| rows::round(db, applied(db)?, &since))
    }

    fn pages(&self, wanted: Vec<Wanted>) -> Coming<Vec<Page>> {
        self.read(move |db| wanted.iter().map(|one| rows::page(db, one)).collect())
    }

    fn heads(
        &self,
        spaces: Vec<(AccountId, SpaceId)>,
    ) -> Coming<Vec<(SpaceId, Option<HeadNumber>)>> {
        let sm = self.sm.clone();
        Box::pin(async move { heads_of(&sm, spaces).await.map_err(unread) })
    }
}

/// The numbers of the heads of these spaces ([`rows::heads`]). They are read as every other answer from the registry: a
/// group that follows another root key than this server is not believed.
///
/// # Errors
/// The database did not answer in time, is damaged, or belongs to another root key.
async fn heads_of(
    sm: &StateMachine,
    spaces: Vec<(AccountId, SpaceId)>,
) -> Result<Vec<(SpaceId, Option<HeadNumber>)>, MetaError> {
    look::look(sm, move |view| rows::heads(view, &spaces)).await
}

#[cfg(test)]
#[path = "source_test.rs"]
mod tests;
