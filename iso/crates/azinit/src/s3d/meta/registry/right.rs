//! A change that somebody asked for, with the right by which he asked ([`RaftRequest::Asked`]).
//!
//! The server that he talks to looked the right up before it took his question. That server can be behind: Anna takes
//! Bob out of a folder on one server, and in the same second Bob writes a file into it on another. So the right is
//! looked up once more in the step in which the change applies, by the same function and the rows of this step. The
//! entry that took Bob out stands before his or after it, and the file is there in the one case and not in the other.
//!
//! An order of the registry gets the question and the answer with it ([`By`]). It has to be an order of this right, of this person and
//! about this space, or it is refused.

use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::LeaderTime;
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::check::{may, May, Whether};
use azlin_registry::dispatch::By;
use rusqlite::Transaction;

use super::super::db::{MetaDb, MetaError};
use super::checks::Checker;
use super::SqlRegistry;

/// `request` as somebody asked for it. `whether` is the question that his server put to the registry.
#[must_use]
pub fn asked(whether: &Whether, request: RaftRequest) -> RaftRequest {
    RaftRequest::Asked {
        by: to_vec(whether),
        inner: Box::new(request),
    }
}

/// Applies a change if whoever asked for it still may. The time that counts is the one of the entry: a right that was
/// given until noon ends for every server of the group at the same entry.
///
/// # Errors
/// The question for the right does not read, or the database did not answer. The caller gives the whole transaction up.
/// A right that could not be looked up is never taken as a yes or a no.
pub fn apply(
    tx: &Transaction<'_>,
    index: u64,
    by: &[u8],
    inner: &RaftRequest,
    checker: &Checker,
) -> Result<RaftResponse, MetaError> {
    let whether: Whether = from_slice(by)
        .map_err(|why| MetaError::Encoding(format!("by which right somebody asks: {why}")))?;
    let registry = SqlRegistry::new(tx);
    let looked = may(&registry, checker.teams(), &whether, time_of(tx, inner)?);
    match looked.map_err(|why| registry.why(why))? {
        May::Yes(yes) => {
            let by = By::Asked {
                whether: &whether,
                yes: &yes,
            };
            MetaDb::apply_any(tx, index, inner, by, checker)
        }
        May::Never | May::Smaller | May::Ended | May::Behind | May::Expired | May::Revoked(_) => {
            Ok(RaftResponse::RightGone)
        }
    }
}

/// The time of a change: the one that the leader wrote into it, or that of the newest entry before it that has one. Not
/// every change has a time of its own, for example one part of an upload.
fn time_of(tx: &Transaction<'_>, inner: &RaftRequest) -> Result<LeaderTime, MetaError> {
    let latest = MetaDb::leader_time_in(tx)?;
    let time = inner.time().map_or(latest, |own| own.max(latest));
    let time = u64::try_from(time)
        .map_err(|_| MetaError::Encoding("a change with a time before 1970".into()))?;
    Ok(LeaderTime::from_secs(time))
}

#[cfg(test)]
#[path = "../registry_right_test.rs"]
mod tests;
