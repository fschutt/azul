//! The way to [`Stops`] from outside the log: the start of the server, its status page, and the two orders of the operator.
//!
//! A server that leaves an entry alone applies no later one, so an order about that entry cannot come through the log. It comes in on
//! the admin port of each server.
//!
//! Example: entry 50 stopped server 2 three times. `azctl meta skip 50` reads the status of every server ([`RaftNode::meta_log`]) and
//! sees that none of them has applied it. The operator signs, and AzCtl sends the signed word to one server after the other ([`skip`]).
//! If the disk under meta.db was the fault, the operator puts a new one in and has the server try once more ([`retry`]).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use azlin_metabatch::BatchStats;
use azlin_metasafety::guard::{Retry, Taken};
use azlin_metasafety::skip::SkipError;
use azlin_metasafety::{EntryHash, GuardError, SignedSkip, SkipPlace, Stuck};
use azlin_proto::admin_doc::{
    parse_object, GroupState, LogEntryName, LogWrites, MetaLog, MetaRetryAnswer, MetaSkipAnswer,
    MetaSkipRequest,
};
use azlin_proto::placement::names::{ClusterName, NotAClusterName};
use azlin_proto::placement::sign::MapTrust;
use azlin_regbase::{BoundError, LeaderTime, LogIndex, MetaGroupId, SmallText};
use openraft::{BasicNode, StoredMembership};

use super::stops::{passed_over, Halt, Stops};
use super::{Membership, RaftNode};
use crate::s3d::map::MapState;
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::meta::StateMachine;

/// Why the server does not start: it would not know which entries it has to leave alone or to pass over.
#[derive(Debug, thiserror::Error)]
pub enum NoStops {
    #[error("[map] cluster in node.toml: {0}")]
    Cluster(#[from] NotAClusterName),
    #[error("the name of this release: {0}")]
    Release(BoundError),
    #[error("meta.db: {0}")]
    MetaDb(#[from] MetaError),
    #[error(transparent)]
    Notes(#[from] Halt),
}

/// The state machine that asks [`Stops`] before each entry. Its notes lie in `meta_dir`, beside meta.db. `cluster` is the name in
/// node.toml, `map` holds the keys that may sign, and `release` is the release of this program.
///
/// # Errors
/// The notes cannot be read. The server must not start then.
///
/// Caller: the start of the server, before the Raft core.
pub fn guarded(
    sm: StateMachine,
    meta_dir: &Path,
    cluster: &str,
    map: Option<&MapState>,
    release: &str,
) -> Result<StateMachine, NoStops> {
    let place = SkipPlace {
        cluster: ClusterName::parse(cluster)?,
        group: MetaGroupId::FIRST,
    };
    let release = SmallText::new(release).map_err(NoStops::Release)?;
    let db = MetaDb::open_reader(&sm.db_path)?;
    let stops = Stops::open(meta_dir, place, &trust_of(map), &db, release)?;
    Ok(sm.with_stops(Arc::new(stops)))
}

/// The keys that this server knows from its disk. A server without a map trusts no key.
fn trust_of(map: Option<&MapState>) -> MapTrust {
    map.map_or_else(MapTrust::default, |map| map.trust(&[]))
}

impl RaftNode {
    /// How this server stands to the log of its metadata group. None in a tool, which keeps no notes about entries.
    ///
    /// Caller: `GET /admin/status`.
    pub async fn meta_log(&self) -> Option<MetaLog> {
        // The order counts. An entry that is passed over between the two reads is then named in both of them. The other way round it
        // would be in neither, and AzCtl would take it for an applied one.
        let stand = self.sm.stops()?.stand();
        let read = self
            .sm
            .read(|db| Ok::<_, MetaError>((servers_in(db)?, passed_over(&db.conn)?)));
        let state = match read.await {
            Ok((mut servers, passed)) => {
                // one that the group has just let in may stand in the log and not yet in meta.db
                if let Membership::Read(members) = self.membership() {
                    servers.extend(members.into_keys());
                }
                Some(GroupState {
                    servers: servers.into_iter().collect(),
                    passed_over: passed.into_iter().map(name_of).collect(),
                })
            }
            Err(why) => {
                log::warn!(target: "azlin::raft", "what stands about the group in meta.db cannot be read: {why}");
                None
            }
        };
        Some(MetaLog {
            applied: stand.applied.get(),
            stuck: stand.stuck.map(|left| name_of(left.at())),
            skips: stand.waiting.into_iter().map(name_of).collect(),
            state,
            writes: writes_of(&self.queue_stats()),
        })
    }
}

/// The servers in the last list of the group that this copy has applied.
fn servers_in(db: &MetaDb) -> Result<BTreeSet<u64>, MetaError> {
    let Some(bytes) = db.meta_get("membership")? else {
        return Ok(BTreeSet::new());
    };
    let list: StoredMembership<u64, BasicNode> =
        postcard::from_bytes(&bytes).map_err(|why| MetaError::Encoding(why.to_string()))?;
    Ok(list.nodes().map(|(id, _)| *id).collect())
}

fn name_of(at: Stuck) -> LogEntryName {
    LogEntryName {
        index: at.index.get(),
        entry: at.entry.to_string(),
    }
}

fn writes_of(stats: &BatchStats) -> LogWrites {
    LogWrites {
        batches: stats.batches,
        requests: stats.requests,
        max_queued: stats.max_queued,
        peak_per_second: stats.peak_per_second.peak(),
        waits: (0..azlin_metabatch::WAIT_BUCKETS)
            .map(|bucket| stats.waits.count(bucket))
            .collect(),
    }
}

/// Why an order of the operator was not carried out.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    /// The order itself is wrong.
    #[error("{0}")]
    NotAnOrder(String),
    /// It does not count here.
    #[error(transparent)]
    NotTaken(GuardError),
    /// The server cannot keep it. Another try can help.
    #[error("{0}")]
    NotKept(String),
}

impl Refused {
    /// The status of the answer.
    const fn code(&self) -> u16 {
        match self {
            Refused::NotAnOrder(_) => 400,
            Refused::NotTaken(_) => 409,
            Refused::NotKept(_) => 500,
        }
    }
}

impl From<GuardError> for Refused {
    fn from(why: GuardError) -> Refused {
        match why {
            GuardError::Note(fault) => Refused::NotKept(fault.to_string()),
            GuardError::Skip(SkipError::Store(fault)) => Refused::NotKept(fault.to_string()),
            GuardError::Skip(_) | GuardError::NotTheNext { .. } => Refused::NotTaken(why),
        }
    }
}

/// The body of a request as its type.
fn asked<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Refused> {
    parse_object(body)
        .map_err(|why| Refused::NotAnOrder(azlin_proto::scrub::serde_message(&why.to_string())))
}

/// `POST /admin/meta/skip`: the operator signed that one entry is passed over. The answer comes when the word is on the disk.
///
/// # Errors
/// The status and the words of the answer.
pub async fn skip(
    node: &RaftNode,
    map: Option<&MapState>,
    now: i64,
    body: &[u8],
) -> Result<MetaSkipAnswer, (u16, String)> {
    let trust = trust_of(map);
    let body = body.to_vec();
    on_stops(node, move |stops| take_skip(stops, &trust, now, &body)).await
}

fn take_skip(
    stops: &Stops,
    trust: &MapTrust,
    now: i64,
    body: &[u8],
) -> Result<MetaSkipAnswer, Refused> {
    let MetaSkipRequest { signed } = asked(body)?;
    let signed = SignedSkip::from_bytes(signed.as_bytes())
        .map_err(|why| Refused::NotAnOrder(why.to_string()))?;
    // a key that was replaced long ago would count for a clock that stands before 1970
    let now = u64::try_from(now)
        .map_err(|_| Refused::NotKept("the clock of this server is not set".into()))?;
    let taken = stops.take_skip(signed, trust, LeaderTime::from_secs(now))?;
    log::warn!(target: "azlin::raft", "the operator's word that an entry is passed over: {taken:?}");
    Ok(match taken {
        Taken::Waits => MetaSkipAnswer::Waits,
        Taken::WaitedAlready => MetaSkipAnswer::WaitedAlready,
        Taken::BehindUs { applied } => MetaSkipAnswer::BehindUs {
            applied: applied.get(),
        },
    })
}

/// `POST /admin/meta/retry`: the operator has this server try the entry again that it leaves alone. The Raft core starts again by itself
/// within half a minute, and with it the entry.
///
/// # Errors
/// The status and the words of the answer.
pub async fn retry(node: &RaftNode, body: &[u8]) -> Result<MetaRetryAnswer, (u16, String)> {
    let body = body.to_vec();
    on_stops(node, move |stops| try_again(stops, &body)).await
}

fn try_again(stops: &Stops, body: &[u8]) -> Result<MetaRetryAnswer, Refused> {
    let LogEntryName { index, entry } = asked(body)?;
    let entry = EntryHash::parse(&entry)
        .ok_or_else(|| Refused::NotAnOrder("`entry` is not the hash of an entry".into()))?;
    let index = LogIndex::new(index);
    let answer = stops.retry(Stuck { index, entry })?;
    log::warn!(target: "azlin::raft", "the operator wants entry {index} tried again: {answer:?}");
    Ok(match answer {
        Retry::TriesAgain => MetaRetryAnswer::TriesAgain,
        Retry::SkipWaits => MetaRetryAnswer::SkipWaits,
        Retry::NotStuck { applied } => MetaRetryAnswer::NotStuck {
            applied: applied.get(),
        },
    })
}

/// Asks the notes on a thread that may wait: an entry that is being applied holds them, and an order is written to the disk.
async fn on_stops<T: Send + 'static>(
    node: &RaftNode,
    ask: impl FnOnce(&Stops) -> Result<T, Refused> + Send + 'static,
) -> Result<T, (u16, String)> {
    let sm = node.sm.clone();
    let answer = tokio::task::spawn_blocking(move || match sm.stops() {
        Some(stops) => ask(stops),
        None => Err(Refused::NotKept(
            "this server keeps no notes about entries".into(),
        )),
    });
    answer
        .await
        .unwrap_or_else(|why| Err(Refused::NotKept(format!("the order did not end: {why}"))))
        .map_err(|why| (why.code(), why.to_string()))
}

#[cfg(test)]
#[path = "stops_door_test.rs"]
mod tests;
