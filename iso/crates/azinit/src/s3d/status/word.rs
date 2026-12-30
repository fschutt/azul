//! What this server says about itself with every heartbeat, under its own signature.
//!
//! azctl waits for this word before it stops the next server for an update, and before it takes pieces away from an old place. The
//! columns that the heartbeat writes beside it are for people who look into the database.

use azlin_proto::server_word::{
    Facts, HeldList, HeldMap, MissingPieces, PlacedPieces, Readiness, RepairAhead,
};
use azlin_proto::{admin_doc::RaftRole, pghealth::PgHealth};

use super::super::raft::Metrics;
use super::super::Node;

/// What the heartbeat has counted for its row.
pub(super) struct Counted<'a> {
    pub ready: bool,
    pub role: RaftRole,
    /// The missing pieces, or a negative number when they could not be read.
    pub missing: i64,
    pub bytes_left: i64,
    pub rate: i64,
    pub used: u64,
    pub total: u64,
    /// The labels of the disks that failed.
    pub failed: &'a [String],
    /// None on a server without disks for pieces.
    pub placed: Option<&'a PgHealth>,
}

/// The word of `node`, said at `now` by its own clock.
pub(super) fn facts(node: &Node, m: &Metrics, counted: &Counted<'_>, now: i64) -> Facts {
    let mark = node
        .control
        .map()
        .and_then(|map| map.memory())
        .and_then(|held| held.mark().ok());
    Facts {
        server: node.node_id,
        said_at: now,
        release: node.release.clone(),
        started_at: node.started_at,
        ready: if counted.ready {
            Readiness::Ready
        } else {
            Readiness::NotReady
        },
        role: counted.role,
        term: m.current_term,
        applied: m.last_applied.as_ref().map_or(0, |entry| entry.index),
        raft_protocol: azlin_proto::raft::PROTOCOL,
        disk_used: counted.used,
        disk_total: counted.total,
        failed_disks: counted.failed.to_vec(),
        missing: u64::try_from(counted.missing)
            .map_or(MissingPieces::Unreadable, MissingPieces::Known),
        repair: RepairAhead {
            bytes_left: u64::try_from(counted.bytes_left).unwrap_or(0),
            rate: u64::try_from(counted.rate).unwrap_or(0),
        },
        last_scrub_at: i64::try_from(
            node.repair
                .last_scrub_at
                .load(std::sync::atomic::Ordering::Relaxed),
        )
        .unwrap_or(0),
        map: mark.map_or(HeldMap::None, HeldMap::Map),
        placed: counted.placed.map_or(PlacedPieces::NoneHere, |health| {
            PlacedPieces::Report(Box::new(health.clone()))
        }),
        databases: HeldList::None,
    }
}
