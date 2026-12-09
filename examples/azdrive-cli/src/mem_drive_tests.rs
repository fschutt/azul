//! A bucket in memory with faults, for the uploader's tests. Tests only.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};

use azul_storage::{ByteRange, Credentials, Drive, DriveError, ListPage, ListRequest, ObjectInfo};

use crate::{
    link::DriveLink,
    upload::{Handle, Opener},
};

/// What goes wrong on purpose.
#[derive(Debug, Default)]
pub struct Faults {
    /// Every put answers with this.
    pub put: Option<DriveError>,
    /// Every read comes back with its first byte changed.
    pub corrupt_reads: bool,
    /// `head` says the object is one byte shorter than it is.
    pub short_head: bool,
}

#[derive(Debug, Default)]
pub struct Inner {
    pub objects: BTreeMap<String, Vec<u8>>,
    pub faults: Faults,
    pub puts: u64,
    pub range_reads: u64,
}

/// The bucket.
#[derive(Clone, Debug, Default)]
pub struct MemDrive(pub Arc<Mutex<Inner>>);

impl MemDrive {
    /// # Panics
    ///
    /// When another test thread panicked while it held the bucket.
    pub fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }
}

impl Drive for MemDrive {
    fn list(&self, _request: &ListRequest) -> Result<ListPage, DriveError> {
        Ok(ListPage {
            folders: Vec::new(),
            objects: Vec::new(),
            next: None,
        })
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.with(|s| {
            s.objects
                .get(key)
                .cloned()
                .ok_or_else(|| DriveError::NotFound {
                    key: key.to_string(),
                })
        })
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.with(|s| {
            s.range_reads += 1;
            let corrupt = s.faults.corrupt_reads;
            let bytes = s.objects.get(key).ok_or_else(|| DriveError::NotFound {
                key: key.to_string(),
            })?;
            let start = usize::try_from(range.start).unwrap_or(usize::MAX);
            if start >= bytes.len() {
                return Err(DriveError::InvalidRange {
                    key: key.to_string(),
                });
            }
            let end = range
                .end
                .map_or(bytes.len(), |e| {
                    usize::try_from(e).unwrap_or(usize::MAX).saturating_add(1)
                })
                .min(bytes.len());
            let mut out = bytes[start..end].to_vec();
            if corrupt {
                out[0] ^= 1;
            }
            Ok(out)
        })
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.with(|s| {
            s.puts += 1;
            if let Some(e) = &s.faults.put {
                return Err(e.clone());
            }
            s.objects.insert(key.to_string(), bytes.to_vec());
            Ok(())
        })
    }

    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.with(|s| {
            s.objects.remove(key);
            Ok(())
        })
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.with(|s| {
            let short = s.faults.short_head;
            let bytes = s.objects.get(key).ok_or_else(|| DriveError::NotFound {
                key: key.to_string(),
            })?;
            Ok(ObjectInfo {
                key: key.to_string(),
                size: (bytes.len() - usize::from(short)) as u64,
                modified: None,
                etag: None,
            })
        })
    }
}

struct MemHandle(MemDrive);

impl Handle for MemHandle {
    fn drive(&self) -> &dyn Drive {
        &self.0
    }
}

/// Opens the bucket, and remembers which access key it was asked to sign with.
#[derive(Clone, Debug, Default)]
pub struct MemOpener {
    pub drive: MemDrive,
    pub keys: Arc<Mutex<Vec<String>>>,
}

impl Opener for MemOpener {
    fn open(
        &self,
        _link: &DriveLink,
        credentials: Credentials,
        _resume_dir: &Path,
    ) -> Result<Box<dyn Handle>, String> {
        self.keys
            .lock()
            .unwrap()
            .push(credentials.access_key_id.clone());
        Ok(Box::new(MemHandle(self.drive.clone())))
    }
}
