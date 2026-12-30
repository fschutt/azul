//! A storage comes back from its off-site copy.
//!
//! Example: the three servers burnt down on Friday. The operator has the copy at another provider and his recovery kit. He sets up three new
//! servers, and nothing is on them.
//!
//! ```text
//!  operator   reads the newest snapshot of the copy, works out how far every list goes, and signs that table   azctl restore
//!             reads the list beside the copies: who was erased or thrown out after the snapshot
//!  server 1   fetches the same snapshot and list, works the same table out, and prepares its database         start.rs
//!             ends, starts again, and puts the prepared database in the place of its empty one                 begin.rs
//!             leads a group of one server. The signed map brings the others in, and they get everything from it
//!             writes the files back, one by one                                                                offsite::restore
//! ```
//!
//! The rows of the accounts are there before the first client gets in, and with them the signed record of the restore. So a laptop that has seen
//! more than the copy has hears from the first answer on what happened, and does not take the storage for one that hides something.
//!
//! What the devices do with the record is in `libs/chain`, and what is signed in `azlin_registry::restore`.

pub mod begin;
pub mod start;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_erasure::Journal;
use azlin_proto::admin_doc::{parse_object, RestoreBeginAnswer, RestoreBeginRequest};
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::sync::restore::MapKeys;
use azlin_wire::head::Header;
use azlin_wire::verbs::SignedRestore;

use super::meta::db::{MetaDb, MetaError};
use super::offsite::{self, journal, DavClient};
use super::{Node, NodeError};
use start::{Here, NotPrepared, Order};

/// Where a restore is prepared, beside meta.db.
pub(crate) const FOLDER: &str = "restore";

/// How long the answer has to reach the operator before the store ends.
const ANSWER_FIRST: Duration = Duration::from_secs(2);

/// Why this server does not begin with the copy. It goes on as before.
#[derive(Debug, thiserror::Error)]
enum Refused {
    #[error("{0}")]
    NotAnOrder(String),
    /// Only an empty server takes the place of a lost storage. On another one the copy would go over what people have written since.
    #[error("this server has {0} of its own; a storage comes back on servers that have nothing")]
    NotEmpty(&'static str),
    #[error("{0}")]
    NotNow(String),
    #[error(transparent)]
    NotPrepared(#[from] NotPrepared),
    #[error("{0}")]
    Failed(String),
}

impl Refused {
    const fn code(&self) -> u16 {
        match self {
            Refused::NotAnOrder(_) => 400,
            Refused::NotEmpty(_) | Refused::NotPrepared(_) => 409,
            Refused::NotNow(_) => 503,
            Refused::Failed(_) => 500,
        }
    }
}

/// `POST /admin/offsite/begin`: this server becomes the first one of the storage that comes back. When the database is ready, the store ends,
/// and it begins with that database when it is started again.
///
/// # Errors
/// The status and the words of the answer. Nothing has changed then.
pub async fn order(node: &Arc<Node>, body: &[u8]) -> Result<RestoreBeginAnswer, (u16, String)> {
    match prepare(node, body).await {
        Ok(answer) => {
            crate::event!(
                log::Level::Warn,
                "meta_restored",
                "restore {} is prepared with {} accounts and {} spaces: the store starts again and begins with it",
                answer.number,
                answer.accounts,
                answer.spaces
            );
            tokio::spawn(async {
                tokio::time::sleep(ANSWER_FIRST).await;
                std::process::exit(0);
            });
            Ok(answer)
        }
        Err(why) => {
            crate::event!(
                log::Level::Error,
                "offsite_error",
                "the storage does not come back: {why}"
            );
            Err((why.code(), why.to_string()))
        }
    }
}

async fn prepare(node: &Arc<Node>, body: &[u8]) -> Result<RestoreBeginAnswer, Refused> {
    let asked: RestoreBeginRequest = parse_object(body)
        .map_err(|why| Refused::NotAnOrder(azlin_proto::scrub::serde_message(&why.to_string())))?;
    let order = read(&asked)?;
    let one_at_a_time = node.offsite.begins.try_lock();
    let _held = one_at_a_time
        .map_err(|_| Refused::NotNow("another restore is being prepared here".into()))?;
    let has = node.sm.read(has_of_its_own).await;
    if let Some(what) = has.map_err(|why| Refused::NotNow(why.to_string()))? {
        return Err(Refused::NotEmpty(what));
    }
    let maps = node.control.map().ok_or_else(|| {
        Refused::NotNow("this server has no signed map, so it knows no key of the operator".into())
    })?;
    let now = u64::try_from(crate::util::now())
        .map_err(|_| Refused::NotNow("the clock of this server is not set".into()))?;
    let (term, index) = place_in_the_log(node).map_err(|why| Refused::NotNow(why.to_string()))?;
    let here = Here {
        me: node.node_id,
        issuer: maps.starts_from(),
        now: LeaderTime::from_secs(now),
        term,
        index,
    };
    let keys = MapKeys::new(maps.trust(&[]), here.now);

    let folder = node.meta_paths.dir.join(FOLDER);
    anew(&folder).map_err(|why| Refused::Failed(format!("{}: {why}", folder.display())))?;
    let copy = offsite::client(node)
        .ok_or_else(|| Refused::NotNow("node.toml names no off-site copy".into()))?;
    let snapshot = folder.join("snapshot.db");
    let beside = fetch(&copy, &asked, &snapshot).await?;
    let made = tokio::task::spawn_blocking(move || {
        start::prepare(&folder, &snapshot, &beside, &order, &here, &keys)
    });
    let made = made
        .await
        .map_err(|why| Refused::Failed(format!("the work did not end: {why}")))??;
    Ok(RestoreBeginAnswer {
        number: made.number.get(),
        accounts: made.accounts,
        spaces: made.spaces,
        left_out: made.left_out,
        stay_out: made.stay_out,
    })
}

fn read(asked: &RestoreBeginRequest) -> Result<Order, Refused> {
    let record = azlin_proto::hex_decode(&asked.record)
        .and_then(|bytes| SignedRestore::decode(&bytes).ok())
        .ok_or_else(|| Refused::NotAnOrder("`record` is not the record of a restore".into()))?;
    Ok(Order {
        blake3: asked.blake3.clone(),
        record,
    })
}

/// What this server has already, `None` when it is empty.
fn has_of_its_own(db: &MetaDb) -> Result<Option<&'static str>, MetaError> {
    for (table, what) in [("reg_account", "accounts"), ("objects", "files")] {
        let ask = format!("select exists(select 1 from {table})");
        if db.conn.query_row(&ask, [], |row| row.get::<_, bool>(0))? {
            return Ok(Some(what));
        }
    }
    Ok(None)
}

/// The term and the last entry that this server knows of the group that it is in now. It has done nothing yet, so both are small.
fn place_in_the_log(node: &Node) -> Result<(u64, u64), NodeError> {
    let raft = node.raft.handle();
    let raft = raft.ok_or_else(|| NodeError::Unavailable("the log is being started".into()))?;
    let metrics = raft.metrics().borrow().clone();
    Ok((metrics.current_term, metrics.last_log_index.unwrap_or(0)))
}

/// An empty folder. What an earlier try left there is thrown away, but not a database that waits for the next start.
fn anew(folder: &Path) -> std::io::Result<()> {
    if crate::util::present::present(&folder.join(start::READY))? {
        return Err(std::io::Error::other(
            "a restore is prepared here already and begins when the store starts again",
        ));
    }
    if crate::util::present::present(folder)? {
        std::fs::remove_dir_all(folder)?;
    }
    std::fs::create_dir_all(folder)
}

/// Fetches the snapshot that the operator has read, and the list beside the copies. Without the list a stolen phone that was thrown out after the
/// snapshot would be in again, so the storage does not come back before the list is there.
async fn fetch(
    copy: &DavClient,
    asked: &RestoreBeginRequest,
    to: &Path,
) -> Result<Journal, Refused> {
    let groups = offsite::copy_groups(copy).await.map_err(Refused::NotNow)?;
    let group = groups.iter().find(|group| group.dir == asked.group);
    let group = group.ok_or_else(|| {
        Refused::NotAnOrder(format!("the copy has no directory `{}`", asked.group))
    })?;
    let taken = offsite::fetch_snapshot(&copy.at(&group.dir), asked.snapshot, to);
    let taken = taken.await.map_err(Refused::NotNow)?.ok_or_else(|| {
        Refused::NotNow("the snapshot does not say when it was made, so nobody knows which lines of the list it lacks".into())
    })?;
    let beside = journal::read(copy, &groups, group, taken);
    let beside = beside.await.map_err(Refused::NotNow)?;
    if journal::name_of(&beside) != asked.journal {
        return Err(Refused::NotAnOrder(
            "the list beside the copies is not the one that the operator has read: look whether an old server still writes there, and order it again"
                .into(),
        ));
    }
    Ok(beside)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
