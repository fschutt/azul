//! The index over a space: the one of every encrypted drive, without the work that clears away. Before each change it asks whether the storage
//! still has the objects that the change names.

use std::{path::PathBuf, sync::Arc};

use azul_storage::{
    crypto::{DriveKey, ObjectId},
    encrypted::{IndexChange, IndexEntry, IndexPage, IndexProvider, NameIndex, Upkept},
    meta::{IndexProfile, Leaves, LiveObjects, Maintenance, MetaIndexProvider, ReclaimMode, ReclaimOptions, Released, RestoreSource},
    packing::PackOptions,
    Drive, DriveError, ListRequest,
};

use super::log::SpaceLog;

pub(super) struct SpaceIndex {
    index: MetaIndexProvider,
    log: Arc<SpaceLog>,
}

impl SpaceIndex {
    pub(super) fn new(device_name: String, folder: Option<PathBuf>, restore: RestoreSource, log: Arc<SpaceLog>) -> SpaceIndex {
        let index = MetaIndexProvider::new(IndexProfile {
            device_name,
            cache_root: folder.map(|folder| folder.join("index")),
            lazy: true,
            packing: true,
            new_files: azul_storage::content::NewFiles::Chunks,
            restore,
            reclaim: ReclaimOptions::off(),
        });
        SpaceIndex { index, log }
    }
}

/// The index, which takes no file whose bytes the storage has lost ([`SpaceLog::while_naming`]).
struct Checked {
    index: Arc<dyn NameIndex>,
    log: Arc<SpaceLog>,
}

impl NameIndex for Checked {
    fn get(&self, path: &str) -> Result<Option<IndexEntry>, DriveError> {
        self.index.get(path)
    }

    fn get_fresh(&self, path: &str) -> Result<Option<IndexEntry>, DriveError> {
        self.index.get_fresh(path)
    }

    fn live_objects(&self, now: u64) -> Result<Option<LiveObjects>, DriveError> {
        self.index.live_objects(now)
    }

    fn give_up(&self, objects: &[ObjectId]) -> Result<(), DriveError> {
        self.index.give_up(objects)
    }

    fn list(&self, request: &ListRequest) -> Result<IndexPage, DriveError> {
        self.index.list(request)
    }

    fn apply(&self, changes: Vec<IndexChange>) -> Result<Released, DriveError> {
        let named = |change: &IndexChange| match change {
            IndexChange::Put { entry, .. } => entry.bucket_object().map(|object| object.bucket_key()),
            IndexChange::Remove { .. } | IndexChange::Keep { .. } => None,
        };
        let named: Vec<String> = changes.iter().filter_map(named).collect();
        self.log.while_naming(&named, || self.index.apply(changes))
    }
}

impl IndexProvider for SpaceIndex {
    fn open_index(&self, drive: &str, bucket: Arc<dyn Drive>, drive_key: &DriveKey) -> Result<Arc<dyn NameIndex>, DriveError> {
        Ok(Arc::new(Checked {
            index: self.index.open_index(drive, bucket, drive_key)?,
            log: Arc::clone(&self.log),
        }))
    }

    fn packing(&self, drive: &str) -> Option<PackOptions> {
        self.index.packing(drive)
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
