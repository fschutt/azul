//! The drive a member that writes gets: before each write it asks whether the member still may, and
//! whether the space takes changes under the key it was opened with.
//!
//! A drive lives longer than one call: a pass over a synced folder writes thousands of files. Somebody
//! can be removed meanwhile, and what is written then must not be under a key they have. A write that
//! has begun is finished.

use std::{io::Read, path::Path, sync::Arc};

use azul_storage::{
    checked::{CheckedUpload, FileCheck},
    BatchDelete, BatchMove, BatchPut, BatchStream, Ctl, Drive, Precondition,
};

use crate::{
    space::{Files, Gate},
    util::Result,
};

pub(crate) struct GuardedDrive {
    files: Arc<Files>,
    gate: Gate,
}

impl GuardedDrive {
    pub(crate) fn new(files: Arc<Files>, gate: Gate) -> GuardedDrive {
        GuardedDrive { files, gate }
    }

    /// The files, when a write may begin.
    fn write(&self) -> Result<&Files> {
        self.gate.ask().map(|()| self.files.as_ref())
    }

    /// A batch asks once, and is refused item by item.
    fn batch<T>(&self, items: usize, write: impl FnOnce(&Files) -> Vec<Result<T>>) -> Vec<Result<T>> {
        match self.write() {
            Ok(files) => write(files),
            Err(why) => (0..items).map(|_| Err(why.clone())).collect(),
        }
    }
}

impl azul_storage::DriveDelegate for GuardedDrive {
    fn below(&self) -> &dyn Drive {
        self.files.as_ref()
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        self.write()?.put(key, bytes)
    }

    fn delete(&self, key: &str) -> Result<()> {
        self.write()?.delete(key)
    }

    fn put_from(&self, key: &str, body: &mut dyn Read) -> Result<u64> {
        self.write()?.put_from(key, body)
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        self.write()?.put_if(key, bytes, condition)
    }

    fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.write()?.copy(from, to)
    }

    fn create_folder(&self, prefix: &str) -> Result<()> {
        self.write()?.create_folder(prefix)
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.write()?.rename(from, to)
    }

    fn delete_folder(&self, prefix: &str) -> Result<()> {
        self.write()?.delete_folder(prefix)
    }

    fn remove_empty_folder(&self, prefix: &str) -> Result<bool> {
        self.write()?.remove_empty_folder(prefix)
    }

    fn put_file(&self, key: &str, path: &Path, ctl: &dyn Ctl) -> Result<u64> {
        self.write()?.put_file(key, path, ctl)
    }

    fn put_file_checked(&self, key: &str, path: &Path, check: &FileCheck, ctl: &dyn Ctl) -> Result<CheckedUpload> {
        self.write()?.put_file_checked(key, path, check, ctl)
    }

    fn put_from_if(&self, key: &str, body: &mut dyn Read, condition: &Precondition) -> Result<Option<String>> {
        self.write()?.put_from_if(key, body, condition)
    }

    fn put_file_if(&self, key: &str, path: &Path, condition: &Precondition, ctl: &dyn Ctl) -> Result<Option<String>> {
        self.write()?.put_file_if(key, path, condition, ctl)
    }

    fn put_many(&self, items: &[BatchPut<'_>]) -> Vec<Result<Option<String>>> {
        self.batch(items.len(), |files| files.put_many(items))
    }

    fn delete_many(&self, items: &[BatchDelete<'_>]) -> Vec<Result<()>> {
        self.batch(items.len(), |files| files.delete_many(items))
    }

    fn move_many(&self, items: &[BatchMove<'_>]) -> Vec<Result<()>> {
        self.batch(items.len(), |files| files.move_many(items))
    }

    fn put_from_many(&self, items: &mut [BatchStream<'_>]) -> Vec<Result<Option<String>>> {
        self.batch(items.len(), |files| files.put_from_many(items))
    }
}

azul_storage::delegate_drive!(GuardedDrive);

#[cfg(test)]
#[path = "guard_test.rs"]
mod guard_test;
