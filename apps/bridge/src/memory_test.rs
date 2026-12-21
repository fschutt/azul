//! A drive another device changes while a request looks at it.

use std::sync::{Arc, Mutex};

use azul_storage::{ByteRange, Drive, DriveError, ListPage, ListRequest, ObjectInfo, Precondition};

use super::MemoryDrive;

type Change = Box<dyn FnOnce(&MemoryDrive) + Send>;

/// `inner`, on which `change` is made right after the first look at `key` was answered.
pub(crate) struct ChangedAfterLook {
    pub inner: Arc<MemoryDrive>,
    key: String,
    change: Mutex<Option<Change>>,
}

impl ChangedAfterLook {
    pub fn new(
        inner: Arc<MemoryDrive>,
        key: &str,
        change: impl FnOnce(&MemoryDrive) + Send + 'static,
    ) -> ChangedAfterLook {
        ChangedAfterLook {
            inner,
            key: key.to_string(),
            change: Mutex::new(Some(Box::new(change))),
        }
    }
}

impl Drive for ChangedAfterLook {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.inner.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.inner.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.inner.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.inner.put(key, bytes)
    }
    fn put_if(
        &self,
        key: &str,
        bytes: &[u8],
        condition: &Precondition,
    ) -> Result<Option<String>, DriveError> {
        self.inner.put_if(key, bytes, condition)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.inner.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        let answer = self.inner.head(key);
        if key == self.key {
            let change = self.change.lock().unwrap().take();
            if let Some(change) = change {
                change(&self.inner);
            }
        }
        answer
    }
}
