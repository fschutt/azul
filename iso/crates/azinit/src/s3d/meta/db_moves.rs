//! One object is hidden, shown again, or its bytes go: what an order of the log of orders does to the tables of the objects.
//!
//! Example: Anna deletes a pack on Friday. Its row stays, with the time in `deleted_at`, and nobody can read it. On Monday she brings it
//! back, and it is there as a new version with the same bytes. If she does not, the registry gives it up when its time is over.
//!
//! Who may do this, and what still needs the object, is said by the registry (`azlin-registry`, `dispatch/sync.rs`). It asks here in the
//! same transaction in which it writes the record.

use rusqlite::{params, Connection, OptionalExtension};

use super::{
    adjust_retained, adjust_share, adjust_usage, current, delete_current, insert_object,
    load_version, set_writer, writer_of, MetaError, Result,
};

/// The time in `deleted_at` of a version that nobody can bring back any more. The regular work purges it with the next page of the
/// bucket, a few chunks at a time: letting the bytes of a thousand objects go at once would hold up the group.
pub const GIVEN_UP: i64 = 0;

/// The newest version of an object that is there or can still come back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newest {
    pub version: u64,
    pub size: i64,
    pub etag: String,
    pub created_at: i64,
    /// `None`: everybody who may can read it.
    pub deleted_at: Option<i64>,
}

pub fn newest(conn: &Connection, bucket: &str, key: &str) -> Result<Option<Newest>> {
    let row = conn
        .prepare_cached(
            "select version, size, etag, created_at, deleted_at from objects where bucket=?1 and key=?2 \
             and (deleted_at is null or deleted_at > ?3) order by version desc limit 1",
        )?
        .query_row(params![bucket, key, GIVEN_UP], |r| {
            Ok(Newest {
                version: r.get::<_, i64>(0)?.unsigned_abs(),
                size: r.get(1)?,
                etag: r.get(2)?,
                created_at: r.get(3)?,
                deleted_at: r.get(4)?,
            })
        })
        .optional()?;
    Ok(row)
}

fn not_there(what: &str) -> MetaError {
    MetaError::Encoding(format!("{what} an object that is not there"))
}

/// Nobody can read the object any more. Its bytes stay.
pub fn hide(conn: &Connection, bucket: &str, key: &str, at: i64) -> Result<()> {
    let there = current(conn, bucket, key)?.ok_or_else(|| not_there("hiding"))?;
    delete_current(conn, bucket, key, &there, at.max(GIVEN_UP + 1)).map(drop)
}

/// The hidden object is there again, as a version with the number of the entry `index`. The copy outside of the cluster goes by these
/// numbers, so it hears of the object once more.
pub fn show(conn: &Connection, index: u64, bucket: &str, key: &str, at: i64) -> Result<()> {
    let hidden = newest(conn, bucket, key)?
        .filter(|newest| newest.deleted_at.is_some())
        .ok_or_else(|| not_there("showing"))?;
    let writer = writer_of(conn, bucket, key, hidden.version)?;
    if hidden.version == index {
        // it came with this very entry and went again: one version has one number
        conn.execute(
            "update objects set deleted_at=null, created_at=?4 where bucket=?1 and key=?2 and version=?3",
            params![bucket, key, index as i64, at],
        )?;
        adjust_retained(conn, bucket, -hidden.size)?;
    } else {
        let mut object =
            load_version(conn, bucket, key, hidden.version)?.ok_or_else(|| not_there("showing"))?;
        object.created_at = at;
        object.deleted_at = None;
        insert_object(conn, index, bucket, key, &object)?;
        set_writer(conn, bucket, key, index, writer.as_deref())?;
        // the new version has the same chunks, so the old row is not needed
        give_up(conn, bucket, key)?;
    }
    adjust_usage(conn, bucket, hidden.size, 1)?;
    adjust_share(conn, bucket, writer.as_deref(), hidden.size, 1)
}

/// The deleted versions of an object can go. The regular work purges them.
pub fn give_up(conn: &Connection, bucket: &str, key: &str) -> Result<()> {
    conn.execute(
        "update objects set deleted_at=?3 where bucket=?1 and key=?2 and deleted_at is not null",
        params![bucket, key, GIVEN_UP],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "db_moves_test.rs"]
mod tests;
