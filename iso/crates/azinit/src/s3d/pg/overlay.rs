//! Whether this server's disks answer right now: the part of the liveness overlay a server can
//! know by itself. A disk whose write or sync failed is down with I/O errors (out at once), a
//! disk the map lists for this server but that is not open is down since the engine first saw
//! it so (out after 10 minutes), and a disk taken out for a compaction is in maintenance (never
//! out, writes go to substitutes).
//!
//! Other servers' liveness is not decided here: a server that cannot reach its peers must not
//! declare them out on its own. That belongs to the metadata group's Raft-committed overlay,
//! which the engine's views take for everything but this server's own disks
//! ([`super::PgEngine::set_committed_liveness`]).

use std::collections::HashMap;
use std::sync::Mutex;

use azlin_proto::placement::liveness::{Liveness, Subject};
use azlin_proto::placement::{ClusterMap, DiskId, DiskState, ServerId};

use crate::s3d::store::shard::ShardStore;

/// The longest one maintenance flag lasts; the job renews it while it runs, so a crashed job's
/// flag ends by itself and the disk then counts as down (Ceph's `noout` trap).
pub const MAINTENANCE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);

/// This server's view of its own disks.
#[derive(Default)]
pub struct LocalOverlay {
    /// Since when each disk has been down, as first seen.
    down_since: Mutex<HashMap<DiskId, i64>>,
    /// Disks in maintenance and until when.
    maintenance: Mutex<HashMap<DiskId, i64>>,
}

impl LocalOverlay {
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

    /// The disk's maintenance flag while it lasts.
    pub fn maintenance_until(&self, disk: DiskId, now: i64) -> Option<i64> {
        self.maintenance
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&disk)
            .copied()
            .filter(|u| *u > now)
    }

    /// The liveness of this server's disks in `map` at `now`. A disk that left the map's
    /// placement for good (`Out`, or never `In`) is not reported.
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
            if open && !io_errors {
                down.remove(&d.id);
                out.push((Subject::Disk(d.id), Liveness::Up));
                continue;
            }
            let since = *down.entry(d.id).or_insert(now);
            out.push((Subject::Disk(d.id), Liveness::Down { since, io_errors }));
        }
        out
    }
}
