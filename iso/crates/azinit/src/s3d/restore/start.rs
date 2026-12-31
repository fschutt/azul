//! Makes the database of the first server out of a snapshot of the copy.
//!
//! ```text
//!  the snapshot                         the prepared database
//!    accounts, people, spaces, logs       the same, and the record of the restore with a row for each list
//!                                         without those who were erased or thrown out since: the list beside the copies names them
//!    the signed map, ended keys, locks    the newest ones: super::first_look
//!    files and what lies on which disk    empty: the disks are gone, and the files come back one by one
//!    its place in the log of the group    far above every place that the lost servers can have reached
//!    the servers that voted               this one. The next signed map brings the others in
//! ```
//!
//! This server was the only one that voted in the empty group as well ([`super::alone`]). The others follow it and can choose nobody else.
//!
//! The operator has worked the table of the restore out on his computer and signed its root. This server works it out once more, from the snapshot
//! that it has fetched itself. When the two are not the same, it writes nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use azlin_chain::{RestoreNotice, RestoreOf};
use azlin_erasure::Journal;
use azlin_proto::placement::sign::Issuer;
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::sync::restore::{MapKeys, NotByTheOperator};
use azlin_registry::restore::numbers::CLOCKS_APART_MOST;
use azlin_registry::restore::{out, NotReadable, NotWritten, Plan};
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::RestoreEpoch;
use azlin_wire::verbs::SignedRestore;
use openraft::{BasicNode, CommittedLeaderId, LogId, Membership, StoredMembership};
use serde::{Deserialize, Serialize};

use super::alone::Place;
use super::first_look::{first_look, NotBrought, Says};
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::meta::sm::{file_blake3, quick_check_file};
use crate::util::durable::DurableFile;

/// The prepared database, in the folder of the restore.
pub(crate) const PREPARED: &str = "meta.db";

/// The note that the database is whole and that the store begins with it. It is written last ([`Ready::counts`]).
pub(crate) const READY: &str = "ready.json";

/// How far the log goes on above the highest place that is known. The lost servers have written more after the copy, and a device can know that
/// place. A group writes a few hundred entries a second at most, so this is enough for years.
const INDEX_STEP: u64 = 1 << 32;

/// The tables that begin empty: the files with everything about where they lie, uploads that were going on, the disks that are gone, and the
/// news that a device reads from its last place on. The places of the news belong to the group that is gone, so every device reads its lists anew.
pub(crate) const EMPTIED: [&str; 20] = [
    "objects",
    "chunks",
    "uploads",
    "parts",
    "missing",
    "garbage",
    "bucket_usage",
    "bucket_retained",
    "sessions",
    "orphans",
    "deletes",
    "degraded",
    "purges",
    "liveness",
    "drain_advice",
    "chunk_shards",
    "share_usage",
    "requests",
    "feed",
    "feed_floor",
];

/// The snapshot that a storage began with. The restore of the files goes by this one and not by the newest one, see
/// [`crate::s3d::offsite::SnapshotOf`].
///
/// Example: a program with a fault deleted Anna's files on Monday. The operator goes back to Sunday, and the newest snapshot says that they were
/// deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeganWith {
    /// The directory of its group in the copy.
    pub directory: String,
    /// The number in its name.
    pub index: u64,
}

/// Its row in `sm_meta`.
const BEGAN_WITH: &str = "began_with";

impl BeganWith {
    /// The one that this storage began with, `None` when it began empty.
    ///
    /// # Errors
    /// The database does not answer.
    pub fn of(db: &MetaDb) -> Result<Option<BeganWith>, MetaError> {
        let row = db.meta_get(BEGAN_WITH)?;
        row.map(|row| postcard::from_bytes(&row).map_err(encoding))
            .transpose()
    }
}

/// What the operator has sent.
pub struct Order {
    pub snapshot: BeganWith,
    /// The BLAKE3 of the snapshot that he has read, in hex.
    pub blake3: String,
    pub record: SignedRestore,
}

/// What this server knows of itself.
pub struct Here {
    pub me: u64,
    /// The root key and the cluster that its node.toml names.
    pub issuer: Option<Issuer>,
    pub now: LeaderTime,
    pub place: Place,
}

/// The note beside a prepared database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    /// The server that it was made for.
    pub server: u64,
    /// The number of the restore.
    pub number: u64,
    /// The term in which this server leads the group of the restore for the first time.
    pub term: u64,
    /// The BLAKE3 of the database, in hex.
    pub blake3: String,
}

impl Ready {
    /// Writes the note. From now on the next start of the store begins with the prepared database in `folder`.
    ///
    /// # Errors
    /// The disk does not take it. Then there is no restore, and the next start is one like every other.
    pub fn counts(&self, folder: &Path) -> std::io::Result<()> {
        let note = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        DurableFile::new(folder.join(READY)).replace(&note)
    }
}

/// What was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made {
    pub number: RestoreEpoch,
    pub accounts: u64,
    pub spaces: u64,
    /// Spaces that the table does not cover. The operator saw them before he signed.
    pub left_out: u64,
    /// The lines of the list beside the copies.
    pub stay_out: u64,
}

/// Why there is no database.
#[derive(Debug, thiserror::Error)]
pub enum NotPrepared {
    #[error("the record of the restore does not count: {0}")]
    Record(#[from] NotByTheOperator),
    #[error("the record is about the files of one space and not about the storage")]
    OfOneSpace,
    #[error("the record is from the second {}, and by the clock here it is {}; one of the two clocks is wrong", .signed.as_secs(), .now.as_secs())]
    Clock { signed: LeaderTime, now: LeaderTime },
    #[error("the operator has read another snapshot than the one that came")]
    OtherSnapshot,
    #[error("the snapshot is damaged: {0}")]
    Damaged(String),
    /// Its rows follow another root key. A server that took it would believe the maps of a stranger.
    #[error("the copy belongs to another cluster than the one in node.toml")]
    OtherCluster,
    #[error("{0}")]
    Table(#[from] NotReadable),
    #[error("this server reads other lists in the copy than the operator has signed")]
    OtherTable,
    #[error("{0}")]
    Write(#[from] NotWritten),
    #[error("{0}")]
    NotBrought(#[from] NotBrought),
    #[error("the database: {0}")]
    Database(#[from] MetaError),
    #[error("the registry: {0}")]
    Registry(#[from] StoreError),
    #[error("{0}")]
    Disk(#[from] std::io::Error),
    #[error("the log of the copy has no place left")]
    NoPlace,
}

impl From<rusqlite::Error> for NotPrepared {
    fn from(why: rusqlite::Error) -> NotPrepared {
        NotPrepared::Database(why.into())
    }
}

/// Makes the database in `folder` out of `snapshot`, which it changes and takes away. `beside` is the list beside the copies: whoever is in it stays
/// out. `says` is what the operator has said since the copy was made. The note that comes back is not written yet, so the store does not begin
/// with the database before the caller says so.
///
/// # Errors
/// See [`NotPrepared`].
pub fn prepare(
    folder: &Path,
    snapshot: &Path,
    beside: &Journal,
    order: &Order,
    says: &Says,
    here: &Here,
    keys: &MapKeys,
) -> Result<(Made, Ready), NotPrepared> {
    keys.check(&order.record)?;
    let record = RestoreNotice::from(order.record.clone()).record;
    match record.of {
        RestoreOf::Storage => {}
        RestoreOf::Space { .. } => return Err(NotPrepared::OfOneSpace),
    }
    // A clock that runs a year ahead would take all numbers of that year away.
    let latest = here
        .now
        .as_secs()
        .saturating_add(CLOCKS_APART_MOST.as_secs());
    if record.at.as_secs() > latest {
        return Err(NotPrepared::Clock {
            signed: record.at,
            now: here.now,
        });
    }
    if file_blake3(snapshot)? != order.blake3 {
        return Err(NotPrepared::OtherSnapshot);
    }
    let problems = quick_check_file(snapshot);
    if !problems.is_empty() {
        return Err(NotPrepared::Damaged(problems.join("; ")));
    }

    let db = MetaDb::open(snapshot)?;
    let mut rows = SqlRegistry::new(&db.conn);
    match (rows.issuer()?, &here.issuer) {
        (Some(theirs), Some(ours)) if theirs == *ours => {}
        (Some(_) | None, Some(_) | None) => return Err(NotPrepared::OtherCluster),
    }
    let plan = Plan::read(&rows, record.epoch, record.at)?;
    if !plan.agrees(&record) {
        return Err(NotPrepared::OtherTable);
    }
    plan.write(&mut rows, record.signatures.clone())?;
    out::keep_out(&mut rows, beside)?;
    let last = highest(&db, &here.place)?;
    let db = first_look(db, says, here.me, here.now, last)?;
    let term = begins_alone(&db, here, record.epoch)?;
    let began_with = postcard::to_allocvec(&order.snapshot).map_err(encoding)?;
    db.meta_set(BEGAN_WITH, &began_with)?;

    let prepared = folder.join(PREPARED);
    // a copy without the room of the files that were in the snapshot, and without a WAL beside it
    db.vacuum_into(&prepared)?;
    drop(db);
    std::fs::File::open(&prepared)?.sync_all()?;
    let problems = quick_check_file(&prepared);
    if !problems.is_empty() {
        return Err(NotPrepared::Damaged(problems.join("; ")));
    }
    std::fs::remove_file(snapshot)?;
    let ready = Ready {
        server: here.me,
        number: record.epoch.get(),
        term,
        blake3: file_blake3(&prepared)?,
    };
    let made = Made {
        number: record.epoch,
        accounts: plan.accounts(),
        spaces: count(plan.spaces().len()),
        left_out: count(plan.left_out().len()),
        stay_out: count(beside.lines().count().saturating_add(beside.outs().count())),
    };
    Ok((made, ready))
}

fn count(many: usize) -> u64 {
    u64::try_from(many).unwrap_or(u64::MAX)
}

/// The highest place in a log that is known: that of the copy, or that of the empty group.
fn highest(db: &MetaDb, place: &Place) -> Result<u64, NotPrepared> {
    let last: Option<LogId<u64>> = match db.meta_get("last_applied")? {
        Some(bytes) => postcard::from_bytes(&bytes).map_err(encoding)?,
        None => None,
    };
    Ok(last.map_or(0, |last| last.index).max(place.index))
}

/// Turns the database of a lost group into the one of a group in which this server is alone. The answer is the term of its first election.
///
/// The number of the restore is that term. It is a time in seconds, so it is higher than every term of the lost group and of the empty group in
/// which the new servers are now. That alone does not make them follow: two servers that vote could choose one of themselves with a term that is
/// higher still. They follow because nobody but this server votes ([`super::alone`]).
fn begins_alone(db: &MetaDb, here: &Here, number: RestoreEpoch) -> Result<u64, NotPrepared> {
    let time = db.leader_time()?;
    let index = highest(db, &here.place)?
        .checked_add(INDEX_STEP)
        .ok_or(NotPrepared::NoPlace)?;
    let after_ours = here.place.term.checked_add(1).ok_or(NotPrepared::NoPlace)?;
    let term = number.get().max(after_ours);

    let last = Some(LogId::new(CommittedLeaderId::new(term, here.me), index));
    let alone = BTreeSet::from([here.me]);
    let servers = BTreeMap::from([(here.me, BasicNode::default())]);
    let members = StoredMembership::new(last, Membership::new(vec![alone], servers));
    let now = i64::try_from(number.get()).map_err(|_| NotPrepared::NoPlace)?;

    let tx = db.conn.unchecked_transaction()?;
    for table in EMPTIED {
        tx.execute(&format!("delete from {table}"), [])?;
    }
    // everything here belongs to the lost group: how far it was, who voted, which entries it passed over
    tx.execute("delete from sm_meta", [])?;
    db.meta_set(
        "last_applied",
        &postcard::to_allocvec(&last).map_err(encoding)?,
    )?;
    db.meta_set(
        "membership",
        &postcard::to_allocvec(&members).map_err(encoding)?,
    )?;
    // A new name for the group. The places of the news and the folder in the copy hang on it, so nothing old is taken for something new.
    let name = azlin_proto::hex(&azlin_proto::random_vec(8));
    db.meta_set("group", name.as_bytes())?;
    // no entry of the new group has a time before the restore
    db.meta_set("leader_time", &time.max(now).to_be_bytes())?;
    tx.commit()?;
    Ok(term)
}

fn encoding(why: postcard::Error) -> MetaError {
    MetaError::Encoding(why.to_string())
}

#[cfg(test)]
#[path = "start_test.rs"]
pub(in crate::s3d) mod tests;
