//! The seven handles: `{ ptr, run_destructor }` over a reference-counted engine value.
//!
//! A clone shares the value. The last drop frees it. A default handle holds nothing and every
//! call on it answers an error, so a handle that was not made is never a crash. This is the shape
//! of `Db` in libazul. The structs and their `Clone`, `Default` and `Drop` are written out, one
//! after the other, because the tool that reads this crate for the C API does not read the
//! output of a macro. What the seven share (the reference count, `wrap`, `inner`, `share`) is in
//! `handle.rs`.
//!
//! The methods of each handle are in the module of its name (`client`, `drive`, `space`,
//! `folder`, `cancel`). A build without the engine has the same methods in `stub`; they answer
//! that the module is not in this library.

use core::ffi::c_void;

use crate::{
    handle::{clone_share, drop_share, handle_helpers},
    inner::*,
    types::SyncError,
};

/// The connection to the storage service. Make it with `connect`, open spaces with
/// `open_space`. Every call blocks: run it on a worker thread in a program with a window.
#[repr(C)]
#[derive(Debug)]
pub struct SyncClient {
    /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
    pub ptr: *mut c_void,
    /// Whether dropping this handle gives up its share of the value.
    pub run_destructor: bool,
}

// The engine value is only used through `&self` and keeps its own locks.
unsafe impl Send for SyncClient {}
unsafe impl Sync for SyncClient {}

impl Clone for SyncClient {
    fn clone(&self) -> Self {
        // SAFETY: `ptr` is null or came from `Arc::into_raw` of a `ClientInner`.
        unsafe { clone_share::<ClientInner>(self.ptr) };
        SyncClient { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
    }
}

impl Default for SyncClient {
    fn default() -> Self {
        SyncClient { ptr: core::ptr::null_mut(), run_destructor: false }
    }
}

impl Drop for SyncClient {
    fn drop(&mut self) {
        if self.run_destructor {
            // SAFETY: balances the `into_raw` or the increment that made this share.
            unsafe { drop_share::<ClientInner>(self.ptr) };
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

handle_helpers!(SyncClient, ClientInner);

impl_result!(SyncClient, SyncError, ResultSyncClientSyncError, copy = false, clone = false, [Debug, Clone]);

/// A place bytes live in: a folder (`local`), an S3-compatible bucket (`s3`), a part of
/// another drive (`scoped`), or a drive that retries (`with_retries`). A space is made from a
/// drive with `space`.
#[repr(C)]
#[derive(Debug)]
pub struct StorageDrive {
    /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
    pub ptr: *mut c_void,
    /// Whether dropping this handle gives up its share of the value.
    pub run_destructor: bool,
}

// The engine value is only used through `&self` and keeps its own locks.
unsafe impl Send for StorageDrive {}
unsafe impl Sync for StorageDrive {}

impl Clone for StorageDrive {
    fn clone(&self) -> Self {
        // SAFETY: `ptr` is null or came from `Arc::into_raw` of a `DriveInner`.
        unsafe { clone_share::<DriveInner>(self.ptr) };
        StorageDrive { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
    }
}

impl Default for StorageDrive {
    fn default() -> Self {
        StorageDrive { ptr: core::ptr::null_mut(), run_destructor: false }
    }
}

impl Drop for StorageDrive {
    fn drop(&mut self) {
        if self.run_destructor {
            // SAFETY: balances the `into_raw` or the increment that made this share.
            unsafe { drop_share::<DriveInner>(self.ptr) };
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

handle_helpers!(StorageDrive, DriveInner);

impl_result!(StorageDrive, SyncError, ResultStorageDriveSyncError, copy = false, clone = false, [Debug, Clone]);

/// A part of the storage with its own files: a drive and a prefix. Put and get files, list,
/// delete, link and sync folders with it. Every call blocks.
#[repr(C)]
#[derive(Debug)]
pub struct StorageSpace {
    /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
    pub ptr: *mut c_void,
    /// Whether dropping this handle gives up its share of the value.
    pub run_destructor: bool,
}

// The engine value is only used through `&self` and keeps its own locks.
unsafe impl Send for StorageSpace {}
unsafe impl Sync for StorageSpace {}

impl Clone for StorageSpace {
    fn clone(&self) -> Self {
        // SAFETY: `ptr` is null or came from `Arc::into_raw` of a `SpaceInner`.
        unsafe { clone_share::<SpaceInner>(self.ptr) };
        StorageSpace { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
    }
}

impl Default for StorageSpace {
    fn default() -> Self {
        StorageSpace { ptr: core::ptr::null_mut(), run_destructor: false }
    }
}

impl Drop for StorageSpace {
    fn drop(&mut self) {
        if self.run_destructor {
            // SAFETY: balances the `into_raw` or the increment that made this share.
            unsafe { drop_share::<SpaceInner>(self.ptr) };
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

handle_helpers!(StorageSpace, SpaceInner);

impl_result!(StorageSpace, SyncError, ResultStorageSpaceSyncError, copy = false, clone = false, [Debug, Clone]);

/// A log of a space: lines that are only added, in one order for every member. Open it with
/// `open_log`.
#[repr(C)]
#[derive(Debug)]
pub struct StorageLog {
    /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
    pub ptr: *mut c_void,
    /// Whether dropping this handle gives up its share of the value.
    pub run_destructor: bool,
}

// The engine value is only used through `&self` and keeps its own locks.
unsafe impl Send for StorageLog {}
unsafe impl Sync for StorageLog {}

impl Clone for StorageLog {
    fn clone(&self) -> Self {
        // SAFETY: `ptr` is null or came from `Arc::into_raw` of a `LogInner`.
        unsafe { clone_share::<LogInner>(self.ptr) };
        StorageLog { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
    }
}

impl Default for StorageLog {
    fn default() -> Self {
        StorageLog { ptr: core::ptr::null_mut(), run_destructor: false }
    }
}

impl Drop for StorageLog {
    fn drop(&mut self) {
        if self.run_destructor {
            // SAFETY: balances the `into_raw` or the increment that made this share.
            unsafe { drop_share::<LogInner>(self.ptr) };
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

handle_helpers!(StorageLog, LogInner);

impl_result!(StorageLog, SyncError, ResultStorageLogSyncError, copy = false, clone = false, [Debug, Clone]);

/// A link that was opened: its files, to read and to download. Open it with `open_link`.
#[repr(C)]
#[derive(Debug)]
pub struct StorageSharedLink {
    /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
    pub ptr: *mut c_void,
    /// Whether dropping this handle gives up its share of the value.
    pub run_destructor: bool,
}

// The engine value is only used through `&self` and keeps its own locks.
unsafe impl Send for StorageSharedLink {}
unsafe impl Sync for StorageSharedLink {}

impl Clone for StorageSharedLink {
    fn clone(&self) -> Self {
        // SAFETY: `ptr` is null or came from `Arc::into_raw` of a `SharedLinkInner`.
        unsafe { clone_share::<SharedLinkInner>(self.ptr) };
        StorageSharedLink { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
    }
}

impl Default for StorageSharedLink {
    fn default() -> Self {
        StorageSharedLink { ptr: core::ptr::null_mut(), run_destructor: false }
    }
}

impl Drop for StorageSharedLink {
    fn drop(&mut self) {
        if self.run_destructor {
            // SAFETY: balances the `into_raw` or the increment that made this share.
            unsafe { drop_share::<SharedLinkInner>(self.ptr) };
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

handle_helpers!(StorageSharedLink, SharedLinkInner);

impl_result!(StorageSharedLink, SyncError, ResultStorageSharedLinkSyncError, copy = false, clone = false, [Debug, Clone]);

/// A folder on this computer paired with a folder of a space. `sync_now` runs one pass and
/// blocks until it is done. `start` runs passes in the background until `stop`.
#[repr(C)]
#[derive(Debug)]
pub struct SyncFolder {
    /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
    pub ptr: *mut c_void,
    /// Whether dropping this handle gives up its share of the value.
    pub run_destructor: bool,
}

// The engine value is only used through `&self` and keeps its own locks.
unsafe impl Send for SyncFolder {}
unsafe impl Sync for SyncFolder {}

impl Clone for SyncFolder {
    fn clone(&self) -> Self {
        // SAFETY: `ptr` is null or came from `Arc::into_raw` of a `FolderInner`.
        unsafe { clone_share::<FolderInner>(self.ptr) };
        SyncFolder { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
    }
}

impl Default for SyncFolder {
    fn default() -> Self {
        SyncFolder { ptr: core::ptr::null_mut(), run_destructor: false }
    }
}

impl Drop for SyncFolder {
    fn drop(&mut self) {
        if self.run_destructor {
            // SAFETY: balances the `into_raw` or the increment that made this share.
            unsafe { drop_share::<FolderInner>(self.ptr) };
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

handle_helpers!(SyncFolder, FolderInner);

impl_result!(SyncFolder, SyncError, ResultSyncFolderSyncError, copy = false, clone = false, [Debug, Clone]);

/// A stop flag. Make one, give it to a call that takes one, and `cancel` it from anywhere to
/// stop that call at its next step. A clone is the same flag.
#[repr(C)]
#[derive(Debug)]
pub struct StorageCancel {
    /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
    pub ptr: *mut c_void,
    /// Whether dropping this handle gives up its share of the value.
    pub run_destructor: bool,
}

// The engine value is only used through `&self` and keeps its own locks.
unsafe impl Send for StorageCancel {}
unsafe impl Sync for StorageCancel {}

impl Clone for StorageCancel {
    fn clone(&self) -> Self {
        // SAFETY: `ptr` is null or came from `Arc::into_raw` of a `CancelInner`.
        unsafe { clone_share::<CancelInner>(self.ptr) };
        StorageCancel { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
    }
}

impl Default for StorageCancel {
    fn default() -> Self {
        StorageCancel { ptr: core::ptr::null_mut(), run_destructor: false }
    }
}

impl Drop for StorageCancel {
    fn drop(&mut self) {
        if self.run_destructor {
            // SAFETY: balances the `into_raw` or the increment that made this share.
            unsafe { drop_share::<CancelInner>(self.ptr) };
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

handle_helpers!(StorageCancel, CancelInner);
