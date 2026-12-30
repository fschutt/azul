//! Whether this server's disks answer right now: the part of the liveness overlay a server can
//! know by itself. A disk whose write or sync failed is down with I/O errors (out at once), a
//! disk the map lists for this server but that is not open is down since the engine first saw
//! it so (out after 10 minutes), and a disk taken out for a compaction is in maintenance (never
//! out, writes go to substitutes).
//!
//! Other servers' liveness is not decided here: a server that cannot reach its peers must not
//! declare them out on its own. That belongs to the metadata group's Raft-committed table, which
//! [`ClusterView`] holds and merges with this server's own facts by one rule, for the writers'
//! placement and for every view of the PG engine alike (ARCH27 RF6, K1: the two were merged
//! twice, and the engine dropped the group's word on this server that the writers kept).

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

use azlin_proto::pghealth::AwayMark;
use azlin_proto::placement::liveness::{Liveness, Subject};
use azlin_proto::placement::{ClusterMap, DiskId, DiskState, ServerId};

use crate::s3d::store::shard::ShardStore;

/// The longest one maintenance flag lasts; the job renews it while it runs, so a crashed job's
/// flag ends by itself and the disk then counts as down (Ceph's `noout` trap).
pub const MAINTENANCE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);

/// The cluster's liveness as the metadata group committed it (disks, servers, datacenters), which
/// the liveness loop reads each turn and hands to the writers' placement and to the PG engine.
/// Every view this server builds is [`ClusterView::with_own`] of it: there is no other merge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClusterView {
    committed: Vec<(Subject, Liveness)>,
    /// The last change of who is away that the table has. None before the table was read.
    mark: Option<AwayMark>,
}

impl ClusterView {
    /// The group's committed table as read, with every change of who is away up to `mark`.
    pub fn committed(table: Vec<(Subject, Liveness)>, mark: AwayMark) -> ClusterView {
        ClusterView {
            committed: table,
            mark: Some(mark),
        }
    }

    /// The last change of who is away that this view knows; none before the table was read.
    pub fn mark(&self) -> Option<AwayMark> {
        self.mark
    }

    /// The group's committed table alone: what it says about the other servers' subjects (a
    /// compaction's partners).
    pub fn table(&self) -> &[(Subject, Liveness)] {
        &self.committed
    }

    /// The one rule a view's liveness is made by: `own` (this server's facts at this moment:
    /// its disks under `map`, and its own maintenance flag while it holds) first, then the
    /// group's table for every subject `own` does not name. So the group's word on this server
    /// itself stays unless `own` names it: a server the group counts down or in maintenance is
    /// gone around by every other server, and placing as if it were up would put shards where
    /// no other server looks for them. A disk of this server's that `own` does not report (its
    /// shard disks are not open yet, or the map no longer places on it) keeps the group's word.
    pub fn with_own(&self, own: &[(Subject, Liveness)]) -> Vec<(Subject, Liveness)> {
        let mut out = own.to_vec();
        out.extend(
            self.committed
                .iter()
                .filter(|(s, _)| !own.iter().any(|(o, _)| o == s))
                .copied(),
        );
        out
    }
}

/// This server's view of its own disks, and its own maintenance flag. Private to the PG engine:
/// everything else asks [`super::PgEngine::own_liveness`].
#[derive(Default)]
pub(super) struct LocalOverlay {
    /// Since when each disk has been down, as first seen.
    down_since: Mutex<HashMap<DiskId, i64>>,
    /// Disks in maintenance and until when.
    maintenance: Mutex<HashMap<DiskId, i64>>,
    /// Until when this server is in maintenance (unix seconds, 0 for not): the upgrade gate sets
    /// it before the server goes down. It lives in memory, so a restart clears it, and the next
    /// report without it clears it in the group's table.
    server_until: AtomicI64,
}

impl LocalOverlay {
    /// Puts this server into maintenance until `until` (0 ends it).
    pub fn set_server_maintenance(&self, until: i64) {
        self.server_until.store(until, Ordering::Relaxed);
    }

    /// Puts `disk` into maintenance until `until`; a running job calls it again before then.
    pub fn set_maintenance(&self, disk: DiskId, until: i64) {
        self.maintenance
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(disk, until);
    }

    pub fn clear_maintenance(&self, disk: DiskId) {
        self.maintenance
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&disk);
    }

    /// This server's own facts in `map` at `now`: its disks' liveness, and its maintenance flag
    /// while it holds. A disk that left the map's placement for good (`Out`, or never `In`) is
    /// not reported.
    pub fn entries(
        &self,
        map: &ClusterMap,
        me: ServerId,
        store: &ShardStore,
        now: i64,
    ) -> Vec<(Subject, Liveness)> {
        // a disk a rejoin could not open again is as failed as before
        let mut failed: Vec<DiskId> = store
            .stats()
            .iter()
            .filter(|s| s.failed)
            .map(|s| s.disk)
            .collect();
        failed.extend(store.lost_ids());
        let maintenance = self
            .maintenance
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut down = self.down_since.lock().unwrap_or_else(|p| p.into_inner());
        let mut out = Vec::new();
        for d in map.disks_of(me) {
            if !matches!(d.state, DiskState::In | DiskState::Draining) {
                continue;
            }
            if let Some(until) = maintenance.get(&d.id).filter(|u| **u > now) {
                down.remove(&d.id);
                out.push((Subject::Disk(d.id), Liveness::Maintenance { until: *until }));
                continue;
            }
            let io_errors = failed.contains(&d.id);
            let open = store.has_disk(d.id);
            // A disk with no room for a new volume (`DiskStats::full`) is UP, on purpose (X-DELTA-EDGE
            // T32): it answers every read and holds its shards, which are copies of their groups.
            // Down would put its positions into `away`, count the disk out after ten minutes and
            // rebuild everything it holds on other disks, which fill in turn, for a disk that
            // reads perfectly. That it takes no new shard is the writers' walk to the next
            // candidate and the repair's wait ([`super::heal`]: a refusing home is left alone for
            // the pass), neither of which needs the overlay; a state of its own in the group's
            // table would be a new variant of a committed enum, which is the architecture
            // session's to decide.
            if open && !io_errors {
                down.remove(&d.id);
                out.push((Subject::Disk(d.id), Liveness::Up));
                continue;
            }
            let since = *down.entry(d.id).or_insert(now);
            out.push((Subject::Disk(d.id), Liveness::Down { since, io_errors }));
        }
        out.extend(crate::s3d::placed::own_server(
            me,
            self.server_until.load(Ordering::Relaxed),
            now,
        ));
        out
    }
}
