//! A bucket in memory with faults, for the uploader's tests. Tests only.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};

use azul_storage::{
    s3::object_etag, ByteRange, Credentials, Drive, DriveError, ListPage, ListRequest, ObjectInfo,
    Precondition,
};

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
    /// The key may only add objects under `.azlin/drop/`: nothing is read, listed or deleted.
    pub add_only: bool,
    /// The key sees `.azlin/drop/` and nothing else.
    pub narrow: bool,
    /// The answer of a put names no MD5.
    pub other_etag: bool,
    /// The next put is done and its answer is lost.
    pub lose_answer: bool,
    /// With `add_only`: the key may do one thing more, by mistake.
    pub also: Option<Also>,
}

/// One right too many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Also {
    /// Reads every object and lists nothing: one that is not there is "refused", as S3 answers.
    ReadsUnlisted,
    WritesEverywhere,
    /// Deletes what begins with this.
    Deletes(&'static str),
    /// Lists what begins with this.
    Lists(&'static str),
}

fn refused() -> DriveError {
    DriveError::service(azul_storage::ServiceError {
        status: 403,
        code: "AccessDenied".to_string(),
        ..azul_storage::ServiceError::default()
    })
}

impl Inner {
    fn may_read(&self, key: &str) -> Result<(), DriveError> {
        if self.faults.also == Some(Also::ReadsUnlisted) && self.objects.contains_key(key) {
            return Ok(());
        }
        if self.faults.add_only || (self.faults.narrow && !key.starts_with(".azlin/drop/")) {
            return Err(refused());
        }
        Ok(())
    }

    /// Whether the key is one with few rights, and `also` does not give it this one.
    fn refuses(&self, also: impl Fn(Also) -> bool) -> Result<(), DriveError> {
        if (self.faults.add_only || self.faults.narrow) && !self.faults.also.is_some_and(also) {
            return Err(refused());
        }
        Ok(())
    }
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
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.with(|s| s.refuses(|also| matches!(also, Also::Lists(prefix) if request.prefix.starts_with(prefix))))?;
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
            s.may_read(key)?;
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

    fn put_if(
        &self,
        key: &str,
        bytes: &[u8],
        _condition: &Precondition,
    ) -> Result<Option<String>, DriveError> {
        if self.with(|s| s.objects.contains_key(key)) {
            return Err(DriveError::Conflict {
                key: key.to_string(),
            });
        }
        self.put(key, bytes)?;
        self.with(|s| {
            if std::mem::take(&mut s.faults.lose_answer) {
                return Err(DriveError::Transport("the answer was lost".to_string()));
            }
            Ok(Some(if s.faults.other_etag {
                "kms-0001".to_string()
            } else {
                object_etag(bytes)
            }))
        })
    }

    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.with(|s| {
            s.refuses(|also| matches!(also, Also::Deletes(prefix) if key.starts_with(prefix)))?;
            s.objects.remove(key);
            Ok(())
        })
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.with(|s| {
            s.may_read(key)?;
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

    fn may_add(&self, _key: &str) -> Result<bool, DriveError> {
        self.0.with(|s| s.faults.put.clone().map_or(Ok(!s.faults.other_etag), Err))
    }

    fn may_begin(&self, key: &str) -> Result<(), DriveError> {
        self.0.with(|s| if key.starts_with(".azlin/drop/") { Ok(()) } else { s.refuses(|also| also == Also::WritesEverywhere) })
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
