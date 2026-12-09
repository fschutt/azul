//! Unified `azul.storage` (the Sync SDK).
//!
//! The classes (`SyncClient`, `StorageDrive`, `StorageSpace`, `SyncFolder`, `StorageCancel`,
//! `StorageLog`) and their data types are in the crate `azul-storage-sdk`; `api.json` names them
//! by their path there. This module has what a host that only knows a string cannot give them:
//! the constructors that make the seams (where the sync state lives, the device name) and hand
//! them to the engine.
//!
//! Without the feature `storage` the same functions exist and answer `Unsupported` ("built
//! without the storage module"), so the C API is the same on every target.

use azul_css::AzString;
use azul_core::refany::RefAny;
use azul_layout::callbacks::ResumeCallback;
use azul_storage_sdk::{
    StorageDrive, StorageDriveCallback, StorageS3Config, SyncClient, SyncError, SyncFolder,
};

/// The seams of this library: the sync state under the data root the Azlin apps share.
#[cfg(feature = "storage")]
fn seams() -> azul_storage_sdk::Seams {
    let os_data_dir = azul_layout::file::FilePath::get_data_dir()
        .map(|dir| std::path::PathBuf::from(dir.inner.as_str()))
        .filter(|dir| !dir.as_os_str().is_empty());
    azul_storage_sdk::Seams::host(os_data_dir)
}

/// Connects to the storage service `service` with `login`. `folder:<path>` names a folder that
/// stands in for the service.
///
/// # Errors
///
/// `InvalidName` or `LimitExceeded` for an argument the SDK refuses, `Unsupported` for a service
/// this version cannot sign in to, or the engine's error.
#[cfg(feature = "storage")]
pub fn connect(service: AzString, login: AzString) -> Result<SyncClient, SyncError> {
    SyncClient::connect_with(seams(), service.as_str(), login.as_str())
}

/// Joins the service `service` with the join code of an invitation.
///
/// # Errors
///
/// As `connect`.
#[cfg(feature = "storage")]
pub fn join(service: AzString, join_code: AzString) -> Result<SyncClient, SyncError> {
    SyncClient::join_with(seams(), service.as_str(), join_code.as_str())
}

/// A drive over a folder of this computer.
///
/// # Errors
///
/// `InvalidName` for an empty path, or the engine's error.
#[cfg(feature = "storage")]
pub fn local(path: AzString) -> Result<StorageDrive, SyncError> {
    StorageDrive::local_with(seams(), path.as_str())
}

/// A drive over an S3-compatible bucket.
///
/// # Errors
///
/// `InvalidConfig` for a setting that is wrong, `Unsupported` while this library has no network
/// transport for it, or the engine's error.
#[cfg(feature = "storage")]
pub fn s3(config: StorageS3Config) -> Result<StorageDrive, SyncError> {
    StorageDrive::s3_with(seams(), &config)
}

/// A drive whose files the host program keeps. Every call of the engine becomes a request to
/// `callback`, which answers it. With `serial` the requests take turns, so `callback` need not be
/// thread-safe. `callback` must not call the SDK on this drive.
#[cfg(feature = "storage")]
pub fn custom(data: RefAny, callback: StorageDriveCallback, serial: bool) -> StorageDrive {
    StorageDrive::custom_with(seams(), data, callback, serial)
}

/// Delivers the events of the passes of `folder` to `callback`: the plan, each file that starts
/// and each that ends. `callback` runs on the UI loop with a `StorageSyncEventResult` that its
/// `downcast` reads. A new callback replaces the old one.
#[cfg(feature = "storage")]
pub fn set_on_event(folder: &SyncFolder, data: RefAny, callback: ResumeCallback) {
    folder.set_event_sink(std::sync::Arc::new(move |event| {
        let result = azul_storage_sdk::StorageSyncEventResult { event };
        let _ = azul_layout::request::complete(data.clone(), callback.clone(), result);
    }));
}

/// Connects to the storage service `service` with `login`.
///
/// # Errors
///
/// Always `Unsupported`: this library was built without the storage module.
#[cfg(not(feature = "storage"))]
pub fn connect(_service: AzString, _login: AzString) -> Result<SyncClient, SyncError> {
    Err(SyncError::no_engine())
}

/// Joins the service `service` with the join code of an invitation.
///
/// # Errors
///
/// Always `Unsupported`: this library was built without the storage module.
#[cfg(not(feature = "storage"))]
pub fn join(_service: AzString, _join_code: AzString) -> Result<SyncClient, SyncError> {
    Err(SyncError::no_engine())
}

/// A drive over a folder of this computer.
///
/// # Errors
///
/// Always `Unsupported`: this library was built without the storage module.
#[cfg(not(feature = "storage"))]
pub fn local(_path: AzString) -> Result<StorageDrive, SyncError> {
    Err(SyncError::no_engine())
}

/// A drive over an S3-compatible bucket.
///
/// # Errors
///
/// Always `Unsupported`: this library was built without the storage module.
#[cfg(not(feature = "storage"))]
pub fn s3(_config: StorageS3Config) -> Result<StorageDrive, SyncError> {
    Err(SyncError::no_engine())
}

/// A drive whose files the host program keeps.
///
/// This library was built without the storage module: the drive holds nothing, and every call on
/// it answers `Unsupported`.
#[cfg(not(feature = "storage"))]
pub fn custom(_data: RefAny, _callback: StorageDriveCallback, _serial: bool) -> StorageDrive {
    StorageDrive::default()
}

/// Delivers the events of the passes of `folder` to `callback`.
///
/// This library was built without the storage module: a folder never passes, so no event comes.
#[cfg(not(feature = "storage"))]
pub fn set_on_event(_folder: &SyncFolder, _data: RefAny, _callback: ResumeCallback) {}
