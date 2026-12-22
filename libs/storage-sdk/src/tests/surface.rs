//! The methods of the handles with their exact types. A build with the engine and a build without
//! it must give a handle the same methods, because the C API is made from one of them and runs on
//! the other. Each line coerces a method to a function pointer of the written type: a method
//! whose arguments or result differ does not compile. The test runs in both builds.

use azul_css::{corety::OptionString, AzString, StringVec, U8Vec};

use crate::{
    StorageAccountInfo, StorageBytes, StorageCancel, StorageDrive, StorageFileEntryVec,
    StorageFileVersionVec, StorageGetReport, StorageHeldConflictVec, StorageHeldFileVec, StorageLink, StorageLinkAccess,
    StorageLinkOptions, StorageLinkVec, StorageListPage, StorageLog, StorageLogLineVec, StorageObjectInfo, StorageObjectInfoVec,
    StoragePutOptions, StorageRemoveReport, StorageRetryPolicy, StorageSharedLink,
    StorageSpace, StorageSpaceMemberVec, StorageSpaceRole, StorageAccountDeviceVec, StorageInvitationVec,
    StorageSyncConfig, StorageSyncEventResult, StorageSyncReport, StorageVerifyReport, SyncClient,
    SyncError, SyncFolder, SyncMode, SyncProblemVec, SyncResolution, SyncStatus,
};
use crate::OptionStorageSyncEventResult;

#[test]
fn every_method_of_the_c_surface_has_its_type() {
    let _: fn(&SyncClient, AzString) -> Result<StorageSpace, SyncError> = SyncClient::open_space;
    let _: fn(&SyncClient, AzString) -> Result<StorageSpace, SyncError> = SyncClient::create_space;
    let _: fn(&SyncClient) -> Result<StringVec, SyncError> = SyncClient::list_spaces;
    let _: fn(&SyncClient) -> Result<AzString, SyncError> = SyncClient::invite;
    let _: fn(&SyncClient, AzString) -> Result<AzString, SyncError> = SyncClient::invite_member;
    let _: fn(&SyncClient, AzString, bool) -> Result<StringVec, SyncError> = SyncClient::remove_member;
    let _: fn(&SyncClient) -> Result<StorageAccountDeviceVec, SyncError> = SyncClient::devices;
    let _: fn(&SyncClient, AzString, bool) -> Result<StringVec, SyncError> = SyncClient::remove_device;
    let _: fn(&SyncClient) -> Result<StorageInvitationVec, SyncError> = SyncClient::invitations;
    let _: fn(&SyncClient, AzString) -> Result<StringVec, SyncError> = SyncClient::withdraw_invitation;
    let _: fn(&SyncClient) -> Result<AzString, SyncError> = SyncClient::create_recovery_code;
    let _: fn(&SyncClient, AzString, OptionString) -> Result<StringVec, SyncError> = SyncClient::confirm_recovery_code;
    let _: fn(&SyncClient, AzString, OptionString, bool) -> Result<StorageSharedLink, SyncError> = SyncClient::open_link;
    let _: fn(&SyncClient, AzString) -> Result<(), SyncError> = SyncClient::ask_for_link;
    let _: fn(&SyncClient) -> Result<StorageAccountInfo, SyncError> = SyncClient::info;
    let _: fn(&SyncClient) -> Result<StringVec, SyncError> = SyncClient::lockdown;
    let _: fn(&SyncClient, AzString) -> Result<StringVec, SyncError> = SyncClient::lockdown_cancel;
    let _: fn(&StorageDrive, AzString, bool) -> Result<StorageDrive, SyncError> = StorageDrive::scoped;
    let _: fn(&StorageDrive, StorageRetryPolicy) -> StorageDrive = StorageDrive::with_retries;
    let _: fn(&StorageDrive, AzString) -> Result<StorageSpace, SyncError> = StorageDrive::space;
    let _: fn(&StorageLog, AzString) -> Result<(), SyncError> = StorageLog::append;
    let _: fn(&StorageLog, u64, u32) -> Result<StorageLogLineVec, SyncError> = StorageLog::read;
    let _: fn(&StorageSharedLink) -> AzString = StorageSharedLink::title;
    let _: fn(&StorageSharedLink) -> AzString = StorageSharedLink::message;
    let _: fn(&StorageSharedLink) -> AzString = StorageSharedLink::watermark;
    let _: fn(&StorageSharedLink) -> bool = StorageSharedLink::preview_only;
    let _: fn(&StorageSharedLink) -> bool = StorageSharedLink::allow_reshare;
    let _: fn(&StorageSharedLink) -> bool = StorageSharedLink::takes_files;
    let _: fn(&StorageSharedLink) -> StorageObjectInfoVec = StorageSharedLink::files;
    let _: fn(&StorageSharedLink, AzString) -> Result<StorageBytes, SyncError> = StorageSharedLink::get;
    let _: fn(&StorageSharedLink, AzString, AzString) -> Result<StorageGetReport, SyncError> = StorageSharedLink::get_file;
    let _: fn(&StorageSharedLink, AzString, AzString) -> Result<(), SyncError> = StorageSharedLink::put_file;
    let _: fn(&StorageSpace) -> AzString = StorageSpace::name;
    let _: fn(&StorageSpace, AzString, AzString) -> Result<StorageObjectInfo, SyncError> = StorageSpace::put_file;
    let _: fn(&StorageSpace, AzString, AzString, StoragePutOptions, StorageCancel) -> Result<StorageObjectInfo, SyncError> = StorageSpace::put_file_with;
    let _: fn(&StorageSpace, AzString, U8Vec) -> Result<StorageObjectInfo, SyncError> = StorageSpace::put;
    let _: fn(&StorageSpace, AzString) -> Result<StorageBytes, SyncError> = StorageSpace::get;
    let _: fn(&StorageSpace, AzString, AzString) -> Result<StorageGetReport, SyncError> = StorageSpace::get_file;
    let _: fn(&StorageSpace, AzString, u64, u64) -> Result<StorageBytes, SyncError> = StorageSpace::read_range;
    let _: fn(&StorageSpace, AzString) -> Result<StorageObjectInfo, SyncError> = StorageSpace::head;
    let _: fn(&StorageSpace, AzString) -> Result<StorageObjectInfoVec, SyncError> = StorageSpace::list;
    let _: fn(&StorageSpace, AzString, OptionString, u32) -> Result<StorageListPage, SyncError> = StorageSpace::list_page;
    let _: fn(&StorageSpace, AzString) -> Result<(), SyncError> = StorageSpace::delete_file;
    let _: fn(&StorageSpace, AzString) -> Result<StorageRemoveReport, SyncError> = StorageSpace::delete_folder;
    let _: fn(&StorageSpace, AzString, AzString) -> Result<(), SyncError> = StorageSpace::copy;
    let _: fn(&StorageSpace, AzString, AzString) -> Result<(), SyncError> = StorageSpace::rename;
    let _: fn(&StorageSpace, AzString) -> Result<(), SyncError> = StorageSpace::create_folder;
    let _: fn(&StorageSpace, AzString) -> Result<StorageFileVersionVec, SyncError> = StorageSpace::versions;
    let _: fn(&StorageSpace, AzString, AzString) -> Result<StorageObjectInfo, SyncError> = StorageSpace::restore_version;
    let _: fn(&StorageSpace, AzString, i64) -> Result<StorageObjectInfo, SyncError> = StorageSpace::restore_as_of;
    let _: fn(&StorageSpace, AzString, StorageLinkAccess) -> Result<StorageLink, SyncError> = StorageSpace::create_link;
    let _: fn(&StorageSpace, AzString, StorageLinkOptions) -> Result<StorageLink, SyncError> = StorageSpace::create_link_with;
    let _: fn(&StorageSpace, AzString, AzString) -> Result<(), SyncError> = StorageSpace::approve_link;
    let _: fn(&StorageSpace) -> Result<StorageSpaceMemberVec, SyncError> = StorageSpace::members;
    let _: fn(&StorageSpace) -> Result<StorageLinkVec, SyncError> = StorageSpace::links;
    let _: fn(&StorageSpace, AzString) -> Result<(), SyncError> = StorageSpace::revoke_link;
    let _: fn(&StorageSpace) -> Result<StorageHeldFileVec, SyncError> = StorageSpace::held_files;
    let _: fn(&StorageSpace, AzString) -> Result<StorageObjectInfo, SyncError> = StorageSpace::take_held_file;
    let _: fn(&StorageSpace, AzString) -> Result<(), SyncError> = StorageSpace::refuse_held_file;
    let _: fn(&StorageSpace, AzString) -> Result<StorageLog, SyncError> = StorageSpace::open_log;
    let _: fn(&StorageSpace, AzString, StorageSpaceRole) -> Result<(), SyncError> = StorageSpace::grant;
    let _: fn(&StorageSpace, AzString) -> Result<(), SyncError> = StorageSpace::revoke;
    let _: fn(&StorageSpace, AzString, AzString, SyncMode) -> Result<SyncFolder, SyncError> = StorageSpace::add_sync_folder;
    let _: fn(&StorageSpace, AzString, AzString, SyncMode, StorageSyncConfig) -> Result<SyncFolder, SyncError> = StorageSpace::add_sync_folder_with;
    let _: fn(&StorageSpace, AzString, AzString, SyncMode) -> Result<StorageSyncReport, SyncError> = StorageSpace::estimate;
    let _: fn(&SyncFolder) -> SyncStatus = SyncFolder::status;
    let _: fn(&SyncFolder) -> Result<StorageSyncReport, SyncError> = SyncFolder::sync_now;
    let _: fn(&SyncFolder, StorageCancel) -> Result<StorageSyncReport, SyncError> = SyncFolder::sync_now_with;
    let _: fn(&SyncFolder) -> Result<StorageSyncReport, SyncError> = SyncFolder::estimate;
    let _: fn(&SyncFolder) -> Result<(), SyncError> = SyncFolder::start;
    let _: fn(&SyncFolder) -> () = SyncFolder::stop;
    let _: fn(&SyncFolder) -> () = SyncFolder::pause;
    let _: fn(&SyncFolder) -> () = SyncFolder::resume;
    let _: fn(&SyncFolder) -> () = SyncFolder::cancel;
    let _: fn(&SyncFolder) -> SyncProblemVec = SyncFolder::problems;
    let _: fn(&SyncFolder) -> StorageHeldConflictVec = SyncFolder::conflicts;
    let _: fn(&SyncFolder) -> StorageFileEntryVec = SyncFolder::files;
    let _: fn(&SyncFolder, AzString, SyncResolution) -> Result<(), SyncError> = SyncFolder::resolve;
    let _: fn(&SyncFolder, bool) -> Result<(), SyncError> = SyncFolder::answer_mass_delete;
    let _: fn(&SyncFolder) -> Result<(), SyncError> = SyncFolder::answer_burst;
    let _: fn(&SyncFolder, StringVec, bool) -> Result<(), SyncError> = SyncFolder::pin;
    let _: fn(&SyncFolder, StringVec) -> Result<StringVec, SyncError> = SyncFolder::free_up;
    let _: fn(&SyncFolder, AzString) -> Result<AzString, SyncError> = SyncFolder::fetch;
    let _: fn(&SyncFolder) -> Result<StorageVerifyReport, SyncError> = SyncFolder::verify;
    let _: fn(azul_core::refany::RefAny) -> OptionStorageSyncEventResult = StorageSyncEventResult::downcast;
    // The handles that need no engine.
    let _: fn() -> StorageCancel = StorageCancel::create;
    let _: fn(&StorageCancel) = StorageCancel::cancel;
    let _: fn(&StorageCancel) -> bool = StorageCancel::is_cancelled;
}
