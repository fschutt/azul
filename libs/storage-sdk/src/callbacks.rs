//! The custom drive: how a program in another language gives the SDK a drive of its own.
//!
//! There is one callback, one request enum and one reply enum. The callback gets the host's data
//! and one request; it answers with one reply. The host writes one `switch`. A drive made from it
//! (`StorageDrive::custom`) is used like a folder or a bucket: a space can be opened on it, and a
//! synced folder can sync to it.
//!
//! The six calls every drive has come first (`List`, `Get`, `GetRange`, `Put`, `Delete`, `Head`).
//! The other requests are optional. A host that answers `Unsupported` to one of them gets the
//! default of the engine: a copy is a read and a write, a folder is an empty marker file, a move
//! is a copy and a delete, a folder is removed by listing it. `PutIf` has no default: a synced
//! folder and a put with a condition need a host that answers it.
//!
//! This file imports nothing from the engine, like `types`.

use azul_core::refany::{OptionRefAny, RefAny};
use azul_css::{
    corety::{OptionString, OptionU64},
    AzString, U8Vec,
};

use crate::types::{StorageListPage, StorageObjectInfo, SyncError, SyncErrorKind};

/// What `List` asks: the names under a prefix, one page.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageListRequest {
    /// Only names that start with this. A folder is `mail/inbox/`; the root is empty.
    pub prefix: AzString,
    /// With `/`, names below the next `/` after the prefix are one folder in the answer. Without
    /// it, every name under the prefix is listed.
    pub delimiter: OptionString,
    /// The `next` of the previous answer, to go on after it.
    pub continuation: OptionString,
    /// The most entries of one page. 0 means the host's own page size.
    pub max_keys: u32,
    /// The caller asks again for what the drive keeps. A host that caches its listing reads it
    /// anew.
    pub refresh: bool,
}

/// What `GetRange` asks: some of the bytes of one file.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageGetRange {
    /// The file.
    pub path: AzString,
    /// The first byte.
    pub start: u64,
    /// The last byte, included. `None` reads to the end of the file.
    pub end: OptionU64,
}

/// What `Put` asks: write a file from memory.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageDrivePut {
    /// The file. It is made, or replaced.
    pub path: AzString,
    /// What the file holds.
    pub data: U8Vec,
}

/// What `PutFile` asks: write a file from a file of this computer.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageDrivePutFile {
    /// The file in the drive. It is made, or replaced.
    pub path: AzString,
    /// The file of this computer that the host reads itself, so a big file never sits in memory.
    pub local_path: AzString,
}

/// What `PutIf` asks: write a file from memory, only while a condition holds.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageDrivePutIf {
    /// The file. It is made, or replaced.
    pub path: AzString,
    /// What the file holds.
    pub data: U8Vec,
    /// Write only when no file is at the path.
    pub create_only: bool,
    /// Write only while the file has this tag, as `Head` and `Info` show it.
    pub if_match: OptionString,
}

/// What `Copy` and `Rename` ask: a file or folder, and where it goes.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct StorageCopy {
    /// Where it is now.
    pub from: AzString,
    /// Where it goes. Never over something that is there.
    pub to: AzString,
}

/// What the SDK asks of a custom drive. The first six are required.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq)]
pub enum StorageDriveRequest {
    /// One page of names. Answer `Listed`.
    List(StorageListRequest),
    /// The whole file. Answer `Bytes`.
    Get(AzString),
    /// Part of a file. Answer `Bytes`.
    GetRange(StorageGetRange),
    /// Write a file. Answer `Stored`.
    Put(StorageDrivePut),
    /// Remove a file. A file that is not there is not an error. Answer `Stored`.
    Delete(AzString),
    /// The size and date of a file, without its bytes. Answer `Info`.
    Head(AzString),
    /// Write a file from a local file. Optional. Answer `Info`.
    PutFile(StorageDrivePutFile),
    /// Write a file only while a condition holds, in one step no other writer can come between.
    /// Optional, but a synced folder needs it for its index. Answer `Info` with the new tag, or
    /// `Stored`. When the condition does not hold, write nothing and answer `Failed` with the
    /// kind `Conflict`.
    PutIf(StorageDrivePutIf),
    /// Copy a file inside the drive. Optional. Answer `Stored`.
    Copy(StorageCopy),
    /// Move a file, or (both names end in `/`) a folder with all it holds. Optional. Answer
    /// `Stored`.
    Rename(StorageCopy),
    /// Make a folder (a name that ends in `/`). Optional. Answer `Stored`.
    CreateFolder(AzString),
    /// Remove a folder and all it holds. Optional. Answer `Stored`.
    DeleteFolder(AzString),
}

/// What a custom drive answers.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq)]
pub enum StorageDriveReply {
    /// One page of names, for `List`.
    Listed(StorageListPage),
    /// Bytes, for `Get` and `GetRange`.
    Bytes(U8Vec),
    /// Done, for `Put`, `Delete`, `Copy`, `Rename`, `CreateFolder` and `DeleteFolder`.
    Stored,
    /// What one file is, for `Head` and `PutFile`.
    Info(StorageObjectInfo),
    /// The call failed. The error's kind says how: `NotFound` for a name that is not there,
    /// `Transport` for a failure that may pass.
    Failed(SyncError),
    /// This drive does not do what was asked. For an optional request, the engine does it another
    /// way. For a required one, the call fails with `Unsupported`.
    Unsupported,
}

impl StorageDriveReply {
    /// The reply of a drive that has no host behind it.
    #[must_use]
    pub fn no_host() -> StorageDriveReply {
        StorageDriveReply::Failed(SyncError::new(
            SyncErrorKind::Unsupported,
            "no host program answers for this custom drive: its callback is not registered",
        ))
    }
}

/// The callback of a custom drive: the host's data and one request in, one reply out.
///
/// # Arguments
///
/// * The host's own data, as it was given to `StorageDrive.custom`.
/// * The request: what the SDK wants the drive to do.
///
/// # Returns
///
/// The reply: what the drive did, or why it could not.
pub type StorageDriveCallbackType = extern "C" fn(RefAny, StorageDriveRequest) -> StorageDriveReply;

/// A function and the host's context, for the callback of a custom drive (`StorageDrive.custom`).
#[repr(C)]
pub struct StorageDriveCallback {
    /// The function that answers a request.
    pub cb: StorageDriveCallbackType,
    /// For FFI: the foreign callable. Native Rust code sets this to `None`.
    pub ctx: OptionRefAny,
}

azul_core::impl_callback!(StorageDriveCallback, StorageDriveCallbackType);

impl StorageDriveCallback {
    /// A callback from a function pointer, with no host context.
    #[must_use]
    pub const fn create(cb: StorageDriveCallbackType) -> StorageDriveCallback {
        StorageDriveCallback { cb, ctx: OptionRefAny::None }
    }
}

impl azul_core::host_invoker::HostOut for StorageDriveReply {
    /// A reply that owns nothing. A host that does not write one leaves `Unsupported`, which the
    /// drive reads as "not done this way".
    fn unwritten() -> Self {
        StorageDriveReply::Unsupported
    }
}

// The host invoker of this callback kind (see core/src/host_invoker.rs). A host that is not
// there answers every request with an error that says so.
azul_core::impl_managed_callback! {
    wrapper:        StorageDriveCallback,
    ctx_field:      ctx,
    data:           data: RefAny,
    args:           [request: StorageDriveRequest],
    return_ty:      StorageDriveReply,
    default_ret:    StorageDriveReply::no_host(),
    invoker_static: STORAGE_DRIVE_INVOKER,
    invoker_ty:     AzStorageDriveCallbackInvoker,
    thunk_fn:       az_storage_drive_callback_thunk,
    setter_fn:      AzApp_setStorageDriveCallbackInvoker,
    from_handle_fn: AzStorageDriveCallback_createFromHostHandle,
    from_handle_byref_fn: AzStorageDriveCallback_createFromHostHandleByref,
}
