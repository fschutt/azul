//! Whether a file of the copy is written back, and whether people see it then.
//!
//! The restore sends each file with an entry of its own, which says when the file was deleted, as far as the copy knows. This is asked while
//! the entry is applied, in the same transaction, so nobody can erase the file between the question and the write:
//!
//! ```text
//!   the rows of the space say            the file
//!   it is there                          is written back
//!   Anna deleted it on Monday            is written back and hidden again: she can bring it back until its time is over
//!   it was erased, or the whole account  is not written back
//! ```
//!
//! The rules are in [`azlin_registry::restore::coming`]. A file of the old door has no rows: there the word of the copy counts.

use azlin_proto::raft::{ExemptReason, ObjectMeta, QuotaCheck, RaftRequest};
use azlin_regbase::{LeaderTime, Named};
use azlin_registry::restore::coming::{self, Comes};
use azlin_registry::sync_rows::ObjectAt;
use rusqlite::Connection;

use crate::s3d::meta::db::moves::GIVEN_UP;
use crate::s3d::meta::db::MetaError;
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::native::mark::Mark;
use crate::s3d::native::names::{where_lies, Lies};

/// What becomes of the object that `write` puts there. For every write that belongs to no restore that is [`Comes::There`].
///
/// # Errors
/// The rows of the registry cannot be read.
pub(in crate::s3d) fn comes(conn: &Connection, write: &RaftRequest) -> Result<Comes, MetaError> {
    let (bucket, key, quota, object) = match write.uncharged() {
        RaftRequest::Put {
            bucket,
            key,
            meta,
            quota,
            ..
        }
        | RaftRequest::Commit {
            bucket,
            key,
            meta,
            quota,
            ..
        } => (bucket, key, quota, Some(meta)),
        // A file of many gigabytes comes in parts, and this entry puts them together. It does not say what the copy knows about the file.
        RaftRequest::MultipartComplete {
            bucket, key, quota, ..
        } => (bucket, key, quota, None),
        _ => return Ok(Comes::There),
    };
    match quota {
        // Only the leader itself can write this, see `seal_entry`.
        QuotaCheck::Exempt(ExemptReason::OffsiteRestore) => {}
        QuotaCheck::Enforce(_) => return Ok(Comes::There),
    }
    let hidden = object.and_then(|object| object.deleted_at);
    if hidden.is_some_and(|since| since <= GIVEN_UP) {
        return Ok(Comes::Not);
    }
    match (where_lies(bucket, key), object) {
        (None, _) => Ok(hidden.map_or(Comes::There, |since| Comes::Hidden { since: time(since) })),
        (Some(lies), Some(object)) => of_a_space(conn, lies, object, hidden),
        // No object of a space is that large, and this entry does not say which bytes it has.
        (Some(_), None) => Ok(Comes::Not),
    }
}

fn of_a_space(
    conn: &Connection,
    lies: Lies,
    object: &ObjectMeta,
    hidden: Option<i64>,
) -> Result<Comes, MetaError> {
    // Every object of a space has the hash of its bytes in its mark. Without one the rows cannot say whether this one was erased.
    let Some(mark) = Mark::parse(&object.etag) else {
        return Ok(Comes::Not);
    };
    let Lies {
        account,
        space,
        name,
    } = lies;
    let file = Named {
        name: name.clone(),
        hash: mark.hash,
    };
    let at = ObjectAt {
        account,
        space,
        name,
    };
    let rows = SqlRegistry::new(conn);
    let now = time(object.created_at);
    coming::comes(&rows, &at, &file, hidden.map(time), now).map_err(|why| rows.why(why))
}

/// A time of the store as a time of the registry. No entry has one before 1970.
fn time(secs: i64) -> LeaderTime {
    LeaderTime::from_secs(u64::try_from(secs).unwrap_or(0))
}

/// The same time for the store.
pub(in crate::s3d) fn secs(time: LeaderTime) -> i64 {
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX)
}

#[cfg(test)]
#[path = "file_test.rs"]
mod tests;
