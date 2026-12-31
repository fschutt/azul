//! A storage comes back from its off-site copy.
//!
//! Example: the three servers burnt down on Friday. The operator has the copy at another provider and his recovery kit. He sets up three new
//! servers, and nothing is on them.
//!
//! ```text
//!  operator   reads the newest snapshot of the copy, works out how far every list goes, and signs that table   azctl restore
//!             reads the list beside the copies: who was erased or thrown out after the snapshot
//!             leaves the vote to server 1 alone, so that the others can choose no leader without it            alone.rs
//!  server 1   fetches the same snapshot and list, works the same table out, and prepares its database         start.rs
//!             brings the newest signed map into it, and whom the operator has locked since                     first_look.rs
//!             ends, starts again, and puts the prepared database in the place of its empty one                 begin.rs
//!             leads a group of one server. The signed map brings the others in, and they get everything from it
//!             writes the files back, one by one                                                                offsite::restore, file.rs
//! ```
//!
//! The rows of the accounts are there before the first client gets in, and with them the signed record of the restore. So a laptop that has seen
//! more than the copy has hears from the first answer on what happened, and does not take the storage for one that hides something.
//!
//! What the devices do with the record is in `libs/chain`, and what is signed in `azlin_registry::restore`.

pub mod alone;
pub mod begin;
pub mod file;
pub mod first_look;
pub mod start;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::admin_doc::{parse_object, RestoreBeginAnswer, RestoreBeginRequest};
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::sync::restore::MapKeys;
use azlin_wire::head::Header;
use azlin_wire::verbs::SignedRestore;

use super::meta::db::{MetaDb, MetaError};
use super::meta::StateMachine;
use super::offsite::journal::{self, Beside};
use super::offsite::{self, DavClient};
use super::raft::{Group, RaftNode};
use super::{members_of, Node};
use alone::NotAlone;
use first_look::{Orders, Says};
use start::{BeganWith, Here, Made, NotPrepared, Order, Ready};

/// Where a restore is prepared, beside meta.db.
pub(crate) const FOLDER: &str = "restore";

/// How long the answer has to reach the operator before the store ends.
const ANSWER_FIRST: Duration = Duration::from_secs(2);

/// Why this server does not begin with the copy. It goes on as before.
#[derive(Debug, thiserror::Error)]
pub(super) enum Refused {
    #[error("{0}")]
    NotAnOrder(String),
    /// Only an empty server takes the place of a lost storage. On another one the copy would go over what people have written since.
    #[error("this server has {0} of its own; a storage comes back on servers that have nothing")]
    NotEmpty(&'static str),
    #[error("{0}")]
    NotNow(String),
    #[error(transparent)]
    NotAlone(#[from] NotAlone),
    #[error(transparent)]
    NotPrepared(#[from] NotPrepared),
    /// Somebody wrote into the empty store while the copy was fetched, and has the word that it is saved.
    #[error("while the copy was prepared, this server got {0} of its own. They stay, and the store starts again without the copy")]
    WrittenSince(&'static str),
    #[error("{0}")]
    Failed(String),
}

impl Refused {
    const fn code(&self) -> u16 {
        match self {
            Refused::NotAnOrder(_) => 400,
            Refused::NotEmpty(_)
            | Refused::NotAlone(_)
            | Refused::NotPrepared(_)
            | Refused::WrittenSince(_) => 409,
            Refused::NotNow(_) => 503,
            Refused::Failed(_) => 500,
        }
    }
}

/// `POST /admin/offsite/begin`: this server becomes the first one of the storage that comes back. When the database is ready, the store ends,
/// and it begins with that database when it is started again.
///
/// Nobody loses what he saved in these minutes. The store takes entries as long as the copy is fetched, for example of somebody who signs up. So
/// the log ends first, then this server looks once more whether it is empty, and only then the note is written.
///
/// The work goes on when the operator's connection breaks in the middle of it, see [`to_its_end`].
///
/// # Errors
/// The status and the words of the answer. The store goes on with what it has then, at once or after a new start.
pub async fn order(node: &Arc<Node>, body: &[u8]) -> Result<RestoreBeginAnswer, (u16, String)> {
    let (node, body) = (Arc::clone(node), body.to_vec());
    let begun = to_its_end(async move { begin_with_the_copy(&node, &body).await }).await;
    begun
        .and_then(|begun| begun)
        .map_err(|why| (why.code(), why.to_string()))
}

/// Does the work in a task of its own, so that it comes to its end when nobody waits for the answer any more.
///
/// Example: the operator's laptop loses its connection while the copy is fetched. The future of a request is dropped then, and what it had
/// started would stop at any place: between the end of the log and the new start, for example, and then the store runs and answers nobody. A
/// second order would find the folder free while the first one still writes there.
async fn to_its_end<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> Result<T, Refused> {
    let done = tokio::spawn(work).await;
    done.map_err(|why| Refused::Failed(format!("the work did not end: {why}")))
}

/// The store ends when this is dropped, so it also ends when the work behind the end of its log fails in a way that nobody thought of.
struct Ends<F: FnOnce() + Send + 'static> {
    /// How long the answer has to reach the operator.
    after: Duration,
    /// `None` when it was called.
    end: Option<F>,
}

impl<F: FnOnce() + Send + 'static> Drop for Ends<F> {
    fn drop(&mut self) {
        let Some(end) = self.end.take() else { return };
        let after = self.after;
        // A thread and no task: the runtime may be what went wrong.
        std::thread::spawn(move || {
            std::thread::sleep(after);
            end();
        });
    }
}

/// The process above starts the store again.
fn end_the_store() {
    std::process::exit(0);
}

async fn begin_with_the_copy(node: &Arc<Node>, body: &[u8]) -> Result<RestoreBeginAnswer, Refused> {
    let one_at_a_time = node.offsite.begins.try_lock();
    let Ok(_held) = one_at_a_time else {
        return Err(told(Refused::NotNow(
            "another restore is being prepared here".into(),
        )));
    };
    let (made, ready) = prepare(node, body).await.map_err(told)?;

    let _ends = Ends {
        after: ANSWER_FIRST,
        end: Some(end_the_store),
    };
    node.raft.shutdown().await;
    let folder = node.meta_paths.dir.join(FOLDER);
    let named = members_of(&node.control);
    let me = node.node_id;
    let counts = last_look(me, &node.raft, named.as_ref(), &node.sm, &ready, &folder).await;
    counts.map_err(told)?;
    crate::event!(
        log::Level::Warn,
        "meta_restored",
        "restore {} is prepared with {} accounts and {} spaces: the store starts again and begins with it",
        made.number.get(),
        made.accounts,
        made.spaces
    );
    Ok(RestoreBeginAnswer {
        number: made.number.get(),
        accounts: made.accounts,
        spaces: made.spaces,
        left_out: made.left_out,
        stay_out: made.stay_out,
    })
}

/// Writes the reason into the log of events too: the operator may be gone when it comes.
fn told(why: Refused) -> Refused {
    crate::event!(
        log::Level::Error,
        "offsite_error",
        "the storage does not come back: {why}"
    );
    why
}

/// The last look, after the log of server `me` has ended: no entry comes any more, and no map gives somebody else a vote. When the server is still
/// empty and votes alone, the prepared database in `folder` counts.
pub(super) async fn last_look(
    me: u64,
    raft: &RaftNode,
    named: Option<&Group>,
    sm: &StateMachine,
    ready: &Ready,
    folder: &Path,
) -> Result<(), Refused> {
    alone::votes_alone(me, raft, named)?;
    let has = sm.read(has_of_its_own).await;
    if let Some(what) = has.map_err(|why| Refused::NotNow(why.to_string()))? {
        return Err(Refused::WrittenSince(what));
    }
    let written = ready.counts(folder);
    written.map_err(|why| Refused::Failed(format!("{}: {why}", folder.display())))
}

async fn prepare(node: &Arc<Node>, body: &[u8]) -> Result<(Made, Ready), Refused> {
    let asked: RestoreBeginRequest = parse_object(body)
        .map_err(|why| Refused::NotAnOrder(azlin_proto::scrub::serde_message(&why.to_string())))?;
    let order = read(&asked)?;
    let has = node.sm.read(has_of_its_own).await;
    if let Some(what) = has.map_err(|why| Refused::NotNow(why.to_string()))? {
        return Err(Refused::NotEmpty(what));
    }
    let maps = node.control.map().ok_or_else(|| {
        Refused::NotNow("this server has no signed map, so it knows no key of the operator".into())
    })?;
    let now = u64::try_from(crate::util::now())
        .map_err(|_| Refused::NotNow("the clock of this server is not set".into()))?;
    let named = members_of(&node.control);
    let place = alone::leads_alone(node.node_id, &node.raft, named.as_ref()).await?;
    let here = Here {
        me: node.node_id,
        issuer: maps.starts_from(),
        now: LeaderTime::from_secs(now),
        place,
    };
    let keys = MapKeys::new(maps.trust(&[]), here.now);

    let folder = node.meta_paths.dir.join(FOLDER);
    anew(&folder).map_err(|why| Refused::Failed(format!("{}: {why}", folder.display())))?;
    let copy = offsite::client(node)
        .ok_or_else(|| Refused::NotNow("node.toml names no off-site copy".into()))?;
    let snapshot = folder.join("snapshot.db");
    let beside = fetch(&copy, &asked, &snapshot).await?;
    log::info!(
        target: "azlin::offsite",
        "the list beside the copies was kept until day {} since 1970",
        beside.through
    );
    if node.control.client().is_none() {
        return Err(Refused::NotNow(
            "node.toml names no control database, so nobody knows which accounts and keys the operator has locked since the copy was made".into(),
        ));
    }
    let says = Says {
        maps: Arc::clone(maps),
        orders: Orders::read(node.as_ref()).await.map_err(Refused::NotNow)?,
    };
    let prepared = tokio::task::spawn_blocking(move || {
        start::prepare(
            &folder,
            &snapshot,
            &beside.lines,
            &order,
            &says,
            &here,
            &keys,
        )
    });
    let prepared = prepared
        .await
        .map_err(|why| Refused::Failed(format!("the work did not end: {why}")))?;
    Ok(prepared?)
}

fn read(asked: &RestoreBeginRequest) -> Result<Order, Refused> {
    let record = azlin_proto::hex_decode(&asked.record)
        .and_then(|bytes| SignedRestore::decode(&bytes).ok())
        .ok_or_else(|| Refused::NotAnOrder("`record` is not the record of a restore".into()))?;
    Ok(Order {
        snapshot: BeganWith {
            directory: asked.group.clone(),
            index: asked.snapshot,
        },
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
) -> Result<Beside, Refused> {
    let groups = offsite::copy_groups(copy).await.map_err(Refused::NotNow)?;
    let group = groups.iter().find(|group| group.dir == asked.group);
    let group = group.ok_or_else(|| {
        Refused::NotAnOrder(format!("the copy has no directory `{}`", asked.group))
    })?;
    let there = copy.at(&group.dir);
    let taken = offsite::fetch_snapshot(&there, asked.snapshot, to);
    let taken = taken.await.map_err(Refused::NotNow)?.ok_or_else(|| {
        Refused::NotNow("the snapshot does not say when it was made, so nobody knows which lines of the list it lacks".into())
    })?;
    let beside = journal::read(copy, &groups, group, taken);
    let beside = beside.await.map_err(Refused::NotNow)?;
    if journal::name_of(&beside.lines) != asked.journal {
        return Err(Refused::NotAnOrder(
            "the list beside the copies is not the one that the operator has read: look whether an old server still writes there, and order it again"
                .into(),
        ));
    }
    Ok(beside)
}

#[cfg(test)]
#[path = "bed_test.rs"]
pub(in crate::s3d) mod bed;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
