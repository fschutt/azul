//! Which objects a shelf has, read from this server's copy of the metadata.
//!
//! A shelf can have a million objects, so it is read in pages, and each page is a read of its own. What an object is, for
//! example until when it can come back, says the registry ([`super::allowed::Allowed::list`]).

use azlin_wire::verbs::WhichObjects;
use rusqlite::params;

use super::names::Shelf;
use crate::s3d::meta::db::{prefix_end, MetaDb, MetaError};

/// The most objects of one page.
pub const PAGE: u32 = 1_000;

/// An object as its row has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    /// See [`super::mark::Mark`].
    pub mark: String,
}

/// The question to the database: the bucket, the key behind which the page begins, the end of the shelf, and how many rows.
///
/// Each names its index. Left alone, the database takes the one over all versions that ever were, and a space with three
/// files and ten million deleted ones is read from end to end.
const fn question(which: WhichObjects) -> &'static str {
    match which {
        WhichObjects::There => {
            "select key, etag from objects indexed by objects_current \
             where bucket = ?1 and key > ?2 and key < ?3 \
             and deleted_at is null order by key limit ?4"
        }
        WhichObjects::Hidden => {
            "select key, etag from objects as gone indexed by objects_hidden \
             where bucket = ?1 and key > ?2 and key < ?3 \
             and deleted_at > 0 \
             and not exists (select 1 from objects as newer where newer.bucket = gone.bucket \
                             and newer.key = gone.key \
                             and (newer.deleted_at is null or newer.version > gone.version)) \
             order by key limit ?4"
        }
    }
}

/// The next objects of a shelf behind the key `after`, in the order of their keys and no more than [`PAGE`]. Fewer than that:
/// the shelf ends here.
///
/// `Hidden` are those that somebody deleted and that can still come back. One that was given up is not among them, and neither
/// is a name that has a readable object again.
///
/// # Errors
/// The database cannot be read. That is never "there are none".
pub fn page(
    db: &MetaDb,
    shelf: &Shelf,
    which: WhichObjects,
    after: Option<&str>,
) -> Result<Vec<Row>, MetaError> {
    let prefix = shelf.prefix();
    let end = prefix_end(prefix)
        .ok_or_else(|| MetaError::Unread("a shelf whose keys have no end".to_string()))?;
    let mut rows = db.conn.prepare_cached(question(which))?;
    let bucket = shelf.bucket().as_str();
    let rows = rows.query_map(
        params![bucket, after.unwrap_or(prefix), end, i64::from(PAGE)],
        |row| {
            Ok(Row {
                key: row.get(0)?,
                mark: row.get(1)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<Row>>>()?)
}

#[cfg(test)]
#[path = "listed_test.rs"]
mod tests;
