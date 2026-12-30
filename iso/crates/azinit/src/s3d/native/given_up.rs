//! The objects of azlin/1 whose bytes can go for good.
//!
//! In S3 a deleted object goes when the days of its bucket are over. In azlin/1 the registry says it: a file is hidden for as long
//! as its space keeps deleted files, and it can come back until then. When that time is over, or when an account is erased, the
//! registry gives the object up, and its row in the metadata gets 0 as the time of its deletion.
//!
//! So the daily tick of the leader ([`crate::s3d::repair::retention_tick`]) takes only the rows with a 0 out of the bucket of an
//! account. No time counts there, so a clock that is wrong never deletes a file that somebody can still bring back.

use rusqlite::params;

use super::names::Bucket;
use crate::s3d::meta::db::{MetaDb, MetaError};

/// What was deleted before this second goes: only the rows with a 0.
pub const BEFORE: i64 = 1;

/// So many rows are looked at in one tick. The next one goes on, because these are gone then.
const LOOKED_AT: i64 = 100_000;

/// The accounts that have objects which were given up, by their buckets.
///
/// # Errors
/// The database cannot be read. That is never "there are none".
pub fn buckets(db: &MetaDb) -> Result<Vec<Bucket>, MetaError> {
    let mut rows = db.conn.prepare_cached(
        "select distinct bucket from (
           select bucket from objects indexed by objects_tomb where deleted_at = 0 limit ?1
         ) order by bucket",
    )?;
    let names = rows.query_map(params![LOOKED_AT], |row| row.get::<_, String>(0))?;
    let names = names.collect::<rusqlite::Result<Vec<String>>>()?;
    // a bucket of S3 has the days of its own row, whatever stands in this one
    Ok(names
        .iter()
        .filter_map(|name| Bucket::parse(name))
        .collect())
}

#[cfg(test)]
#[path = "given_up_test.rs"]
mod tests;
