//! Unified `azul.storage` (the Sync SDK).
//!
//! The classes (`SyncClient`, `StorageDrive`, `StorageSpace`, `SyncFolder`, `StorageCancel`,
//! `StorageLog`) and their data types are in the crate `azlin-storage-sdk`; `api.json` names them
//! by their path there. This module has what a host that only knows a string cannot give them:
//! the constructors that make the seams (where the sync state lives, the device name) and hand
//! them to the engine.
//!
//! Without the feature `storage` the same functions exist and answer `Unsupported` ("built
//! without the storage module"), so the C API is the same on every target. Each function is
//! written once, with the two builds inside its body, because the tool that reads this file for
//! `api.json` takes one function of each name.

use azul_core::refany::RefAny;
use azul_css::AzString;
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
/// this version cannot sign in to or for a library built without the storage module, or the
/// engine's error.
pub fn connect(service: AzString, login: AzString) -> Result<SyncClient, SyncError> {
    #[cfg(feature = "storage")]
    {
        SyncClient::connect_with(seams(), service.as_str(), login.as_str())
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (service, login);
        Err(SyncError::no_engine())
    }
}

/// Joins the service `service` with the join code of an invitation.
///
/// # Errors
///
/// As `connect`.
pub fn join(service: AzString, join_code: AzString) -> Result<SyncClient, SyncError> {
    #[cfg(feature = "storage")]
    {
        SyncClient::join_with(seams(), service.as_str(), join_code.as_str())
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (service, join_code);
        Err(SyncError::no_engine())
    }
}

/// A drive over a folder of this computer.
///
/// # Errors
///
/// `InvalidName` for an empty path, `Unsupported` for a library built without the storage
/// module, or the engine's error.
pub fn local(path: AzString) -> Result<StorageDrive, SyncError> {
    #[cfg(feature = "storage")]
    {
        StorageDrive::local_with(seams(), path.as_str())
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = path;
        Err(SyncError::no_engine())
    }
}

/// A drive over an S3-compatible bucket.
///
/// # Errors
///
/// `InvalidConfig` for a setting that is wrong, `Unsupported` while this library has no network
/// transport for it or was built without the storage module, or the engine's error.
pub fn s3(config: StorageS3Config) -> Result<StorageDrive, SyncError> {
    #[cfg(feature = "storage")]
    {
        StorageDrive::s3_with(seams(), &config)
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = config;
        Err(SyncError::no_engine())
    }
}

/// A drive whose files the host program keeps. Every call of the engine becomes a request to
/// `callback`, which answers it. With `serial` the requests take turns, so `callback` need not be
/// thread-safe. `callback` must not call the SDK on this drive. A library built without the
/// storage module gives a drive that holds nothing: every call on it answers `Unsupported`.
pub fn custom(data: RefAny, callback: StorageDriveCallback, serial: bool) -> StorageDrive {
    #[cfg(feature = "storage")]
    {
        StorageDrive::custom_with(seams(), data, callback, serial)
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (data, callback, serial);
        StorageDrive::default()
    }
}

/// Delivers the events of the passes of `folder` to `callback`: the plan, each file that starts
/// and each that ends. `callback` runs on the UI loop with a `StorageSyncEventResult` that its
/// `downcast` reads. A new callback replaces the old one. A library built without the storage
/// module never passes, so no event comes.
pub fn set_on_event(folder: &SyncFolder, data: RefAny, callback: ResumeCallback) {
    #[cfg(feature = "storage")]
    {
        folder.set_event_sink(std::sync::Arc::new(move |event| {
            let result = azul_storage_sdk::StorageSyncEventResult { event };
            let _ = azul_layout::request::complete(data.clone(), callback.clone(), result);
        }));
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (folder, data, callback);
    }
}
