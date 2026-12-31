//! The drive index (`crate::meta`): its buckets, its sealing, its WAL, its git
//! objects and its merges.

mod bucket;
mod cache;
mod git;
/// The encrypted drive over the drive index (feature `encryption`).
#[cfg(feature = "encryption")]
mod index;
mod lost_answers;
mod maintain;
mod merge;
mod objects;
mod pack;
/// The policy and the member wraps (feature `encryption`).
#[cfg(feature = "encryption")]
mod policy;
/// Pointers of a newer format (feature `encryption`).
#[cfg(feature = "encryption")]
mod pointer_versions;
/// A big listing of the drive index in pages (feature `encryption`).
#[cfg(feature = "encryption")]
mod index_paging;
/// The local query cache (feature `index-cache`).
#[cfg(feature = "index-cache")]
mod query_cache;
mod race;
/// A key rotation's manifest swap whose answer is not the truth (X-DELTA-SYNC4-1).
mod reseal;
/// The reclaimer of the data objects of a drive that keeps its history (feature `encryption`).
#[cfg(feature = "encryption")]
mod reclaim;
/// What leaves a drive: the list, the days, the steps of the delete (feature `encryption`).
#[cfg(feature = "encryption")]
mod leaving;
/// The same with several devices, in random orders (feature `encryption`).
#[cfg(feature = "encryption")]
mod leaving_model;
/// The drive index under a new drive key (feature `encryption`).
#[cfg(feature = "encryption")]
mod rekey;
mod repo;
mod restore_epoch;
mod scale;
mod seal;
/// The switch to deleting and the record of the shadow rounds (feature `encryption`).
#[cfg(feature = "encryption")]
mod shadow;
mod shard;
mod sweep;
mod touched;
mod tree;
mod wal;

use std::sync::atomic::{AtomicBool, Ordering};

use super::TempDir;
use crate::{
    meta::{Bucket, DriveBucket, Fetched, FolderBucket, Listed, MemoryBucket, MetaError, Version},
    ByteRange, DriveError, ServiceError,
};

/// A bucket that can be cut off: while it is down, every call fails as a lost
/// connection does.
#[derive(Default)]
pub(crate) struct Unplugged {
    pub inner: MemoryBucket,
    down: AtomicBool,
    refusing: AtomicBool,
}

impl Unplugged {
    pub(crate) fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// While refusing, every call is answered as an Azlin node answers an unpaid drive: 403,
    /// `x-azlin-error: read_only_unpaid`.
    #[cfg_attr(not(feature = "encryption"), allow(dead_code))]
    pub(crate) fn set_refusing(&self, refusing: bool) {
        self.refusing.store(refusing, Ordering::SeqCst);
    }

    fn up(&self) -> Result<(), MetaError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(MetaError::Drive(DriveError::Transport(
                "no connection to the storage".to_string(),
            )));
        }
        if self.refusing.load(Ordering::SeqCst) {
            return Err(MetaError::Drive(DriveError::service(ServiceError {
                status: 403,
                code: "AccessDenied".to_string(),
                message: "the drive takes no writes".to_string(),
                request_id: Some("REQ-UNPAID".to_string()),
                azlin_error: Some(crate::AzlinError::ReadOnlyUnpaid),
                ..ServiceError::default()
            })));
        }
        Ok(())
    }
}

impl Bucket for Unplugged {
    fn read(&self, key: &str) -> Result<Option<(Vec<u8>, Version)>, MetaError> {
        self.up()?;
        self.inner.read(key)
    }
    fn read_if_changed(&self, key: &str, known: &str) -> Result<Fetched, MetaError> {
        self.up()?;
        self.inner.read_if_changed(key, known)
    }
    fn read_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, MetaError> {
        self.up()?;
        Bucket::read_range(&self.inner, key, range)
    }
    fn create(&self, key: &str, bytes: &[u8]) -> Result<Option<Version>, MetaError> {
        self.up()?;
        self.inner.create(key, bytes)
    }
    fn replace(&self, key: &str, bytes: &[u8], known: &str) -> Result<Option<Version>, MetaError> {
        self.up()?;
        self.inner.replace(key, bytes, known)
    }
    fn remove(&self, key: &str) -> Result<(), MetaError> {
        self.up()?;
        self.inner.remove(key)
    }
    fn list_keys(&self, prefix: &str) -> Result<Vec<Listed>, MetaError> {
        self.up()?;
        self.inner.list_keys(prefix)
    }
}

/// One kind of bucket under test, with what keeps it alive.
pub(crate) struct TestBucket {
    pub name: &'static str,
    pub bucket: Box<dyn Bucket>,
    /// The folder of a [`FolderBucket`], removed when dropped.
    pub _dir: Option<TempDir>,
}

/// Every bucket kind: in memory, a folder on disk, a drive with conditional writes.
pub(crate) fn every_bucket() -> Vec<TestBucket> {
    let dir = TempDir::new("meta-bucket");
    vec![
        TestBucket {
            name: "memory",
            bucket: Box::new(MemoryBucket::new()),
            _dir: None,
        },
        TestBucket {
            name: "folder",
            bucket: Box::new(FolderBucket::new(dir.path())),
            _dir: Some(dir),
        },
        TestBucket {
            name: "drive",
            bucket: Box::new(DriveBucket::new(MemoryBucket::new())),
            _dir: None,
        },
    ]
}

/// Every key the drive index writes is an index key as the contract names them (the one prefix
/// the nodes and the apps agree on); the drive's other objects are not.
#[test]
fn every_key_of_the_drive_index_is_an_index_key_of_the_contract() {
    use crate::meta::keys;
    assert_eq!(keys::ROOT, azlin_contract::INDEX_PREFIX);
    for key in [
        keys::MANIFEST.to_string(),
        keys::log(7, "00112233445566778899aabbccddeeff"),
        keys::pack("ab12"),
        keys::idx("ab12"),
        keys::checkpoint(7, "00112233445566778899aabbccddeeff"),
        keys::lease("maintenance"),
    ] {
        assert!(azlin_contract::is_index_key(&key), "{key}");
    }
    for key in [".azlin/keys/recovery.key", "data/ab/ab12", ".azlin/drop/x"] {
        assert!(!azlin_contract::is_index_key(key), "{key}");
    }
}
