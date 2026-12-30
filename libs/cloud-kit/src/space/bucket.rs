//! A space as the bucket below an encrypted drive.

use std::{io::Read, sync::Arc};

use azul_storage::{meta::keys, ByteRange, Drive, DriveError, Limit, ListPage, ListRequest, ObjectInfo, Precondition};

use super::{
    log::SpaceLog,
    objects::{Objects, Sealed},
};

/// Everything of the drive that is no file begins so.
const OWN: &str = ".azlin/";

/// The version of an object that never changes. A new file has a new name.
const NEVER_CHANGES: &str = "1";

pub(super) struct SpaceBucket {
    log: Arc<SpaceLog>,
    objects: Arc<Objects>,
}

/// What lies under a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The newest state of the index. It is the head of the space.
    Manifest,
    /// A log entry or a checkpoint of the index. They stand in the signed entry, so they lie nowhere in the storage.
    Beside,
    /// A pack of the index, or the index of a pack.
    Pack,
    /// A lease, the list of what leaves the drive, the key files of a drive without members. A space has none of them.
    Nowhere,
    /// An object with one or more files.
    Files,
}

impl Place {
    fn of(key: &str) -> Place {
        if key == keys::MANIFEST {
            Place::Manifest
        } else if key.starts_with(keys::LOG_DIR) || key.starts_with(keys::CHECKPOINT_DIR) {
            Place::Beside
        } else if key.starts_with(keys::WAL_DIR) {
            Place::Pack
        } else if key.starts_with(OWN) {
            Place::Nowhere
        } else {
            Place::Files
        }
    }
}

impl SpaceBucket {
    pub(super) fn new(log: Arc<SpaceLog>) -> SpaceBucket {
        let objects = Arc::clone(log.objects());
        SpaceBucket { log, objects }
    }

    fn beside(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.log.beside(key).ok_or_else(|| no_such(key))
    }

    /// Compares a pack with the sum in the entry that names it, once.
    fn is_ours(&self, key: &str) -> Result<(), DriveError> {
        let sum = self.log.sum_of(key).and_then(|sum| sum.sealed()).ok_or_else(|| no_such(key))?;
        self.objects.prove(key, &sum)
    }

    /// Stores an object under a name that nobody has used before.
    fn store(&self, key: &str, body: &mut dyn Read) -> Result<u64, DriveError> {
        let stored = self.objects.store(key, body, 0, Sealed::Dropped)?;
        self.log.went_up(key, &stored);
        Ok(stored.whole)
    }

    fn store_pack(&self, key: &str, mut bytes: &[u8]) -> Result<(), DriveError> {
        // The index of a pack says how long the pack is. The pack goes up first, so its length is known here.
        let pack = key.strip_suffix(".idx").map(|name| format!("{name}.pack"));
        let beside = pack.and_then(|pack| self.log.length_of(&pack)).unwrap_or(0);
        let stored = self.objects.store(key, &mut bytes, beside, Sealed::Kept)?;
        self.log.went_up(key, &stored);
        Ok(())
    }
}

impl Drive for SpaceBucket {
    /// Nobody lists the files of a space by the names of the objects: the names are in the index.
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        match Place::of(&request.prefix) {
            Place::Manifest | Place::Beside | Place::Pack | Place::Nowhere => Ok(ListPage {
                folders: Vec::new(),
                objects: Vec::new(),
                next: None,
            }),
            Place::Files => Err(not_here(&request.prefix, "a list of the objects")),
        }
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        match Place::of(key) {
            Place::Manifest => self.log.manifest(),
            Place::Beside => self.beside(key),
            Place::Pack => {
                self.is_ours(key)?;
                self.objects.whole(key)
            }
            Place::Nowhere => Err(no_such(key)),
            Place::Files => self.objects.whole(key),
        }
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        match Place::of(key) {
            Place::Pack => {
                self.is_ours(key)?;
                self.objects.range(key, range)
            }
            Place::Files => self.objects.range(key, range),
            Place::Nowhere => Err(no_such(key)),
            Place::Manifest | Place::Beside => Err(not_here(key, "a part of a state")),
        }
    }

    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>, DriveError> {
        match Place::of(key) {
            // Before the pieces are fetched. The first one says how many there are.
            Place::Pack | Place::Files => {
                limit.check_object(key, self.head(key)?.size)?;
            }
            // These are in the memory of this device already.
            Place::Manifest | Place::Beside | Place::Nowhere => {}
        }
        let bytes = self.get(key)?;
        limit.check_object(key, bytes.len() as u64)?;
        Ok(bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.put_from(key, &mut { bytes }).map(|_| ())
    }

    fn put_from(&self, key: &str, body: &mut dyn Read) -> Result<u64, DriveError> {
        match Place::of(key) {
            Place::Files => self.store(key, body),
            Place::Manifest | Place::Beside | Place::Pack | Place::Nowhere => Err(not_here(key, "a write without a condition")),
        }
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>, DriveError> {
        match (Place::of(key), condition) {
            (Place::Manifest, Precondition::Matches(known)) => self.log.publish(bytes, known).map(Some),
            // There is always one: a space without an entry has an empty one.
            (Place::Manifest, Precondition::Absent) => Err(DriveError::Conflict { key: key.to_string() }),
            (Place::Beside, Precondition::Absent) => {
                self.log.keep_log(key, bytes);
                Ok(Some(NEVER_CHANGES.to_string()))
            }
            (Place::Pack, Precondition::Absent) => {
                self.store_pack(key, bytes)?;
                Ok(Some(NEVER_CHANGES.to_string()))
            }
            (Place::Files, Precondition::Absent) => {
                self.store(key, &mut { bytes })?;
                Ok(Some(NEVER_CHANGES.to_string()))
            }
            (Place::Beside | Place::Pack | Place::Files, Precondition::Matches(_)) => Err(not_here(key, "another content for the same name")),
            (Place::Nowhere, _) => Err(not_here(key, "this kind of object")),
        }
    }

    fn put_from_if(&self, key: &str, body: &mut dyn Read, condition: &Precondition) -> Result<Option<String>, DriveError> {
        match (Place::of(key), condition) {
            // A film does not have to fit into the memory.
            (Place::Files, Precondition::Absent) => {
                self.store(key, body)?;
                Ok(Some(NEVER_CHANGES.to_string()))
            }
            (Place::Files, Precondition::Matches(_)) | (Place::Manifest | Place::Beside | Place::Pack | Place::Nowhere, _) => {
                let mut bytes = Vec::new();
                body.read_to_end(&mut bytes)?;
                self.put_if(key, &bytes, condition)
            }
        }
    }

    fn conditional_writes(&self) -> bool {
        true
    }

    /// An object that a head has named stays: an old version of a file may need it, and so may a device that was away. What nobody has named
    /// is not named any more, and the storage clears it away by itself.
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        match Place::of(key) {
            Place::Beside | Place::Pack | Place::Files => {
                self.log.is_dropped(key);
                Ok(())
            }
            Place::Manifest => Err(not_here(key, "a drive without a state")),
            Place::Nowhere => Ok(()),
        }
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        let (size, version) = match Place::of(key) {
            Place::Manifest => {
                let (version, size) = self.log.version()?;
                (size, version)
            }
            Place::Beside => (self.beside(key)?.len() as u64, NEVER_CHANGES.to_string()),
            Place::Pack => {
                self.is_ours(key)?;
                (self.objects.head(key)?.0, NEVER_CHANGES.to_string())
            }
            Place::Files => (self.objects.head(key)?.0, NEVER_CHANGES.to_string()),
            Place::Nowhere => return Err(no_such(key)),
        };
        Ok(ObjectInfo {
            key: key.to_string(),
            size,
            modified: None,
            etag: Some(version),
        })
    }
}

fn no_such(key: &str) -> DriveError {
    DriveError::NotFound { key: key.to_string() }
}

fn not_here(key: &str, what: &str) -> DriveError {
    DriveError::Unsupported(format!("\"{key}\": a drive in a space has no use for {what}"))
}

#[cfg(test)]
#[path = "bucket_test.rs"]
mod bucket_test;
