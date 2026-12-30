//! The row of an object for somebody who asks for it.
//!
//! ```text
//!  Bob ──► a server: he may, by its own rows ──► the leader: may he still? ──► the row
//!                                                     └────── one state ──────────┘
//! ```
//!
//! The leader has the newest rows of the objects, so every server asks him for them. The rights that a server looks up are those of its own
//! copy, and they can be older. *Example:* Anna takes Bob out of a folder and then puts a new file there. The server that Bob talks to has heard
//! of neither. It lets his question in, and the leader finds the new file. So the leader looks up once more whether Bob may see it, in the state
//! from which he reads the row, and Bob gets nothing that is newer than his right.
//!
//! "It is not there" is said for good, and a device takes a folder for damaged then. While a storage comes back from a copy, its rows are there
//! before its files. So the same state also says whether the files of this space are all back ([`all_back`]).

use azlin_proto::raft::ObjectMeta;
use azlin_regbase::LeaderTime;
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::check::{may, May, Whether};
use azlin_registry::restore::coming::{all_back, ComesBack};
use serde::{Deserialize, Serialize};

use super::super::db::{MetaDb, MetaError};
use super::super::sm::StateMachine;
use super::look::in_one_state;
use crate::s3d::native::names::{where_lies, Place};
use crate::s3d::NodeError;

/// The question for a row, on its way from the server that somebody talks to, to the leader.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedRow {
    /// Who asks, and with which right: the question that his server put to its own rows.
    by: Vec<u8>,
    bucket: String,
    key: String,
}

impl AskedRow {
    #[must_use]
    pub fn of(whether: &Whether, place: &Place) -> AskedRow {
        AskedRow {
            by: to_vec(whether),
            bucket: place.bucket().as_str().to_string(),
            key: place.key().to_string(),
        }
    }
}

/// Who reads which file is nobody's business in a log.
impl std::fmt::Debug for AskedRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AskedRow({} bytes)", self.by.len())
    }
}

/// What the leader says to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowSays {
    There(Box<ObjectMeta>),
    /// He may see what is there, and there is no such object.
    NotThere,
    /// He may see what is there. The object is not, and it may still come: the storage was lost, and its files are being written back.
    StillComing,
    /// By the leader's rows he may not see it. The server that was asked reads as far as the leader has, and then finds out why.
    RightGone,
}

/// Answers the question from the rows of this server. Only the leader of the metadata group calls it.
///
/// `now` is the clock of this server. When the newest entry of the log is later, its time counts: a right that ended does not come back with a
/// slow clock.
///
/// # Errors
/// The rows were not read. That is neither "there is no such object" nor "he may not".
pub async fn row(
    sm: &StateMachine,
    asked: &AskedRow,
    now: LeaderTime,
) -> Result<RowSays, NodeError> {
    let whether: Whether = from_slice(&asked.by).map_err(|why| {
        // the server in between has written it, so this is a fault of that server
        NodeError::Internal(format!("who asks for an object does not read: {why}"))
    })?;
    let (bucket, key) = (asked.bucket.clone(), asked.key.clone());
    let read = sm.read(move |db| in_the_state(db, &whether, &bucket, &key, now));
    read.await
        .map_err(|why| NodeError::Internal(why.to_string()))
}

fn in_the_state(
    db: &MetaDb,
    whether: &Whether,
    bucket: &str,
    key: &str,
    now: LeaderTime,
) -> Result<RowSays, MetaError> {
    let latest = u64::try_from(db.leader_time()?)
        .map_err(|_| MetaError::Encoding("an entry with a time before 1970".into()))?;
    let now = now.max(LeaderTime::from_secs(latest));
    let yes = match in_one_state(db, |rows| may(rows, db.checker.teams(), whether, now))? {
        May::Yes(yes) => yes,
        May::Never | May::Smaller | May::Ended | May::Behind | May::Expired | May::Revoked(_) => {
            return Ok(RowSays::RightGone);
        }
    };
    let lies = where_lies(bucket, key)
        .ok_or_else(|| MetaError::Unread("somebody asks for an object without a name".into()))?;
    let space = whether.about.space().or(yes.space);
    if yes.owner != Some(lies.account) || space.is_some_and(|space| space != lies.space) {
        return Err(MetaError::Unread(
            "somebody asks for an object with a right that is about another place".into(),
        ));
    }
    if let Some(row) = db.object(bucket, key, false)? {
        return Ok(RowSays::There(Box::new(row)));
    }
    let files = in_one_state(db, |rows| all_back(rows, &lies.account, &lies.space))?;
    Ok(match files {
        ComesBack::Whole => RowSays::NotThere,
        ComesBack::StillComing => RowSays::StillComing,
    })
}

#[cfg(test)]
#[path = "../registry_row_test.rs"]
mod tests;
