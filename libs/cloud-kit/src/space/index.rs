//! The index over a space: the one of every encrypted drive, without the work that clears away.

use std::{path::PathBuf, sync::Arc};

use azul_storage::{
    crypto::DriveKey,
    encrypted::{IndexProvider, NameIndex, Upkept},
    meta::{IndexProfile, Leaves, Maintenance, MetaIndexProvider, ReclaimMode, ReclaimOptions, RestoreSource},
    packing::PackOptions,
    Drive, DriveError,
};

pub(super) struct SpaceIndex(MetaIndexProvider);

impl SpaceIndex {
    pub(super) fn new(device_name: String, folder: Option<PathBuf>, restore: RestoreSource) -> SpaceIndex {
        SpaceIndex(MetaIndexProvider::new(IndexProfile {
            device_name,
            cache_root: folder.map(|folder| folder.join("index")),
            lazy: true,
            packing: true,
            restore,
            reclaim: ReclaimOptions::off(),
        }))
    }
}

impl IndexProvider for SpaceIndex {
    fn open_index(&self, drive: &str, bucket: Arc<dyn Drive>, drive_key: &DriveKey) -> Result<Arc<dyn NameIndex>, DriveError> {
        self.0.open_index(drive, bucket, drive_key)
    }

    fn packing(&self, drive: &str) -> Option<PackOptions> {
        self.0.packing(drive)
    }

    fn reclaim_mode(&self, _drive: &str) -> ReclaimMode {
        ReclaimMode::Off
    }

    /// There is nothing to tidy. Two devices agree by a lease who puts the packs together, and the storage has no lease: over azlin/1 that is
    /// an entry of the log of its own kind, and nobody makes it yet.
    fn upkeep(&self, _drive: &str, _bucket: Arc<dyn Drive>, _drive_key: &DriveKey, _rules: &Maintenance) -> Result<Option<Upkept>, DriveError> {
        Ok(None)
    }

    /// Nothing leaves the drive as long as nobody frees an object.
    fn leaves(&self, _drive: &str, _bucket: Arc<dyn Drive>, _drive_key: &DriveKey) -> Result<Leaves, DriveError> {
        Ok(Leaves::default())
    }
}
