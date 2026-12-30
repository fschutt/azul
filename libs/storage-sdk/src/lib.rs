//! The facade of the Sync SDK.
//!
//! It is what libazul's storage module is made of: seven handles (`SyncClient`, `StorageDrive`,
//! `StorageSpace`, `SyncFolder`, `StorageCancel`, `StorageLog`, `StorageSharedLink`) and plain data around them, all
//! `repr(C)`. The engine (azlin-storage, azlin-cloud-kit, azlin-space-kit) stays Rust behind the handles. This crate
//! converts at the edge: an engine type goes in, a type of `types` comes out.
//!
//! Rules the crate keeps:
//!
//! - Every call blocks and returns a `Result` with one error type, `SyncError`. The error has a
//!   kind a program branches on and a message it shows.
//! - A handle that was not made (`Default`) answers an error. It never crashes.
//! - Every size and count a caller hands in has a cap, checked before any work (`limits`).
//! - No global state. What the host provides (where the state lives, the device name, the
//!   network, a folder that stands in for the service) is one `Seams` value that each client
//!   copies into its spaces and folders.
//!
//! `types` imports nothing from the engine, so it can move into libazul on its own.
//!
//! The engine is the feature `engine`, on by default. A build without it has the same types and
//! handles and the same methods; every method answers `Unsupported` and says that this library
//! was built without the storage module (`stub`). That is what libazul gives to a platform that
//! does not carry the engine, so the generated C API has the same classes everywhere.

extern crate alloc;
#[macro_use]
extern crate azul_css;

#[cfg(feature = "engine")]
mod backend;
pub mod callbacks;
pub mod cancel;
#[cfg(feature = "engine")]
pub mod client;
#[cfg(feature = "engine")]
mod convert;
#[cfg(feature = "engine")]
mod custom;
#[cfg(feature = "engine")]
pub mod drive;
pub mod error;
#[cfg(feature = "engine")]
pub mod folder;
mod handle;
pub mod handles;
mod inner;
pub mod limits;
#[cfg(feature = "engine")]
pub mod link;
#[cfg(feature = "engine")]
pub mod net;
#[cfg(feature = "engine")]
pub mod seams;
#[cfg(feature = "engine")]
pub mod space;
pub mod types;

#[cfg(feature = "engine")]
pub use folder::EventSink;
pub use handles::{StorageCancel, StorageDrive, StorageLog, StorageSharedLink, StorageSpace, SyncClient, SyncFolder};
#[cfg(feature = "engine")]
pub use seams::{HostSettings, Seams};
/// What a host hands its HTTP client in with ([`Seams::with_http`]).
#[cfg(feature = "engine")]
pub use net::{HttpAnswer, HttpFailure, HttpRequest, HttpSender};
/// What a host writes a keyring of its own with ([`Seams::with_system_keyring`]).
#[cfg(feature = "engine")]
pub use azul_storage::keyring::{KeyringError, KeyringStore, Protection};
pub use callbacks::*;
pub use types::*;

/// The methods of the handles in a build without the engine. The tool that reads this crate for
/// the C API skips a module under this `cfg`; the real methods are in the modules above.
#[cfg(any(target_arch = "wasm32", not(feature = "engine")))]
mod stub {
    use azul_css::{corety::OptionString, AzString, StringVec, U8Vec};

    use crate::{
        handles::{StorageCancel, StorageDrive, StorageLog, StorageSharedLink, StorageSpace, SyncClient, SyncFolder},
        types::*,
    };

    fn no_engine<T>() -> Result<T, SyncError> {
        Err(SyncError::no_engine())
    }

    impl SyncClient {
        pub fn open_space(&self, _name: AzString) -> Result<StorageSpace, SyncError> { no_engine() }
        pub fn create_space(&self, _name: AzString) -> Result<StorageSpace, SyncError> { no_engine() }
        pub fn list_spaces(&self) -> Result<StringVec, SyncError> { no_engine() }
        pub fn invite(&self) -> Result<AzString, SyncError> { no_engine() }
        pub fn invite_member(&self, _name: AzString) -> Result<AzString, SyncError> { no_engine() }
        pub fn remove_member(&self, _name: AzString, _at_once: bool) -> Result<StringVec, SyncError> { no_engine() }
        pub fn devices(&self) -> Result<StorageAccountDeviceVec, SyncError> { no_engine() }
        pub fn remove_device(&self, _id: AzString, _at_once: bool) -> Result<StringVec, SyncError> { no_engine() }
        pub fn invitations(&self) -> Result<StorageInvitationVec, SyncError> { no_engine() }
        pub fn withdraw_invitation(&self, _id: AzString) -> Result<StringVec, SyncError> { no_engine() }
        pub fn create_recovery_code(&self) -> Result<AzString, SyncError> { no_engine() }
        pub fn confirm_recovery_code(&self, _code: AzString, _old_code: OptionString) -> Result<StringVec, SyncError> { no_engine() }
        pub fn open_link(&self, _url: AzString, _password: OptionString, _agree_to_log: bool) -> Result<StorageSharedLink, SyncError> { no_engine() }
        pub fn ask_for_link(&self, _url: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn info(&self) -> Result<StorageAccountInfo, SyncError> { no_engine() }
        pub fn lockdown(&self) -> Result<StringVec, SyncError> { no_engine() }
        pub fn lockdown_cancel(&self, _recovery_code: AzString) -> Result<StringVec, SyncError> { no_engine() }
    }

    impl StorageDrive {
        pub fn scoped(&self, _prefix: AzString, _read_only: bool) -> Result<StorageDrive, SyncError> { no_engine() }
        pub fn with_retries(&self, _policy: StorageRetryPolicy) -> StorageDrive { StorageDrive::default() }
        pub fn space(&self, _name: AzString) -> Result<StorageSpace, SyncError> { no_engine() }
    }

    impl StorageLog {
        pub fn append(&self, _line: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn read(&self, _from: u64, _count: u32) -> Result<StorageLogLineVec, SyncError> { no_engine() }
    }

    impl StorageSharedLink {
        pub fn title(&self) -> AzString { AzString::from(String::new()) }
        pub fn message(&self) -> AzString { AzString::from(String::new()) }
        pub fn watermark(&self) -> AzString { AzString::from(String::new()) }
        pub fn preview_only(&self) -> bool { false }
        pub fn allow_reshare(&self) -> bool { false }
        pub fn takes_files(&self) -> bool { false }
        pub fn files(&self) -> StorageObjectInfoVec { StorageObjectInfoVec::from_const_slice(&[]) }
        pub fn get(&self, _name: AzString) -> Result<StorageBytes, SyncError> { no_engine() }
        pub fn get_file(&self, _name: AzString, _local_path: AzString) -> Result<StorageGetReport, SyncError> { no_engine() }
        pub fn put_file(&self, _local_path: AzString, _name: AzString) -> Result<(), SyncError> { no_engine() }
    }

    impl StorageSpace {
        pub fn name(&self) -> AzString { AzString::from(String::new()) }
        pub fn put_file(&self, _local_path: AzString, _path: AzString) -> Result<StorageObjectInfo, SyncError> { no_engine() }
        pub fn put_file_with(&self, _local_path: AzString, _path: AzString, _options: StoragePutOptions, _cancel: StorageCancel) -> Result<StorageObjectInfo, SyncError> { no_engine() }
        pub fn put(&self, _path: AzString, _data: U8Vec) -> Result<StorageObjectInfo, SyncError> { no_engine() }
        pub fn get(&self, _path: AzString) -> Result<StorageBytes, SyncError> { no_engine() }
        pub fn get_file(&self, _path: AzString, _local_path: AzString) -> Result<StorageGetReport, SyncError> { no_engine() }
        pub fn read_range(&self, _path: AzString, _offset: u64, _length: u64) -> Result<StorageBytes, SyncError> { no_engine() }
        pub fn head(&self, _path: AzString) -> Result<StorageObjectInfo, SyncError> { no_engine() }
        pub fn list(&self, _prefix: AzString) -> Result<StorageObjectInfoVec, SyncError> { no_engine() }
        pub fn list_page(&self, _prefix: AzString, _continuation: OptionString, _max_keys: u32) -> Result<StorageListPage, SyncError> { no_engine() }
        pub fn delete_file(&self, _path: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn delete_folder(&self, _path: AzString) -> Result<StorageRemoveReport, SyncError> { no_engine() }
        pub fn copy(&self, _from: AzString, _to: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn rename(&self, _from: AzString, _to: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn create_folder(&self, _path: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn versions(&self, _path: AzString) -> Result<StorageFileVersionVec, SyncError> { no_engine() }
        pub fn restore_version(&self, _path: AzString, _version_id: AzString) -> Result<StorageObjectInfo, SyncError> { no_engine() }
        pub fn restore_as_of(&self, _path: AzString, _time: i64) -> Result<StorageObjectInfo, SyncError> { no_engine() }
        pub fn create_link(&self, _path: AzString, _access: StorageLinkAccess) -> Result<StorageLink, SyncError> { no_engine() }
        pub fn create_link_with(&self, _path: AzString, _options: StorageLinkOptions) -> Result<StorageLink, SyncError> { no_engine() }
        pub fn approve_link(&self, _id: AzString, _member: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn members(&self) -> Result<StorageSpaceMemberVec, SyncError> { no_engine() }
        pub fn links(&self) -> Result<StorageLinkVec, SyncError> { no_engine() }
        pub fn revoke_link(&self, _id: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn held_files(&self) -> Result<StorageHeldFileVec, SyncError> { no_engine() }
        pub fn take_held_file(&self, _id: AzString) -> Result<StorageObjectInfo, SyncError> { no_engine() }
        pub fn refuse_held_file(&self, _id: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn open_log(&self, _name: AzString) -> Result<StorageLog, SyncError> { no_engine() }
        pub fn grant(&self, _principal: AzString, _role: StorageSpaceRole) -> Result<(), SyncError> { no_engine() }
        pub fn revoke(&self, _principal: AzString) -> Result<(), SyncError> { no_engine() }
        pub fn add_sync_folder(&self, _local_path: AzString, _path: AzString, _mode: SyncMode) -> Result<SyncFolder, SyncError> { no_engine() }
        pub fn add_sync_folder_with(&self, _local_path: AzString, _path: AzString, _mode: SyncMode, _config: StorageSyncConfig) -> Result<SyncFolder, SyncError> { no_engine() }
        pub fn estimate(&self, _local_path: AzString, _path: AzString, _mode: SyncMode) -> Result<StorageSyncReport, SyncError> { no_engine() }
    }

    impl SyncFolder {
        pub fn status(&self) -> SyncStatus {
            SyncStatus {
                state: SyncFolderState::Stopped,
                pending: 0,
                conflicts: 0,
                last_sync: azul_core::json::OptionI64::None,
                error: OptionString::None,
                problems: 0,
            }
        }
        pub fn sync_now(&self) -> Result<StorageSyncReport, SyncError> { no_engine() }
        pub fn sync_now_with(&self, _cancel: StorageCancel) -> Result<StorageSyncReport, SyncError> { no_engine() }
        pub fn estimate(&self) -> Result<StorageSyncReport, SyncError> { no_engine() }
        pub fn start(&self) -> Result<(), SyncError> { no_engine() }
        pub fn stop(&self) {}
        pub fn pause(&self) {}
        pub fn resume(&self) {}
        pub fn cancel(&self) {}
        pub fn problems(&self) -> SyncProblemVec { SyncProblemVec::from_const_slice(&[]) }
        pub fn conflicts(&self) -> StorageHeldConflictVec { StorageHeldConflictVec::from_const_slice(&[]) }
        pub fn files(&self) -> StorageFileEntryVec { StorageFileEntryVec::from_const_slice(&[]) }
        pub fn resolve(&self, _path: AzString, _choice: SyncResolution) -> Result<(), SyncError> { no_engine() }
        pub fn answer_mass_delete(&self, _delete_too: bool) -> Result<(), SyncError> { no_engine() }
        pub fn answer_burst(&self) -> Result<(), SyncError> { no_engine() }
        pub fn pin(&self, _paths: StringVec, _on: bool) -> Result<(), SyncError> { no_engine() }
        pub fn free_up(&self, _paths: StringVec) -> Result<StringVec, SyncError> { no_engine() }
        pub fn fetch(&self, _path: AzString) -> Result<AzString, SyncError> { no_engine() }
        pub fn verify(&self) -> Result<StorageVerifyReport, SyncError> { no_engine() }
    }
}

#[cfg(test)]
mod tests;
