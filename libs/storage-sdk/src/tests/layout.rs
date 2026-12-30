//! Layout tests. Every type of the SDK is compared with what a C compiler makes of the same
//! fields: its size, its alignment and the offset of each field. A struct that gets a field, loses
//! one or has two swapped fails here, and so does a type whose field has another type than the
//! list below says. An enum without data is as big as a C `int`, and each variant has the number
//! its position gives it: the languages that read the C header rely on both.

use core::ffi::c_int;
use core::mem::{align_of, offset_of, size_of};

use azul_core::{json::OptionI64, refany::OptionRefAny};
use azul_css::{
    corety::{OptionString, OptionU64},
    AzString, StringVec, U8Vec,
};

use crate::callbacks::*;
use crate::types::*;
use crate::{StorageCancel, StorageDrive, StorageLog, StorageSharedLink, StorageSpace, SyncClient, SyncFolder};

/// The layout C gives a struct whose fields have these (size, alignment), in order: the size, the
/// alignment and the offset of each field.
fn c_struct(fields: &[(usize, usize)]) -> (usize, usize, Vec<usize>) {
    let mut offset: usize = 0;
    let mut align = 1;
    let mut offsets = Vec::new();
    for &(size, field_align) in fields {
        offset = offset.next_multiple_of(field_align);
        offsets.push(offset);
        offset += size;
        align = align.max(field_align);
    }
    (offset.next_multiple_of(align), align, offsets)
}

/// The layout of a `repr(C, u8)` enum: a `u8` tag, then a union of the variants' payloads. A
/// variant without data has the payload (0, 1).
fn c_tagged(payloads: &[(usize, usize)]) -> (usize, usize) {
    let size = payloads.iter().map(|p| p.0).max().unwrap_or(0);
    let align = payloads.iter().map(|p| p.1).max().unwrap_or(1);
    let (total, total_align, _) = c_struct(&[(1, 1), (size.next_multiple_of(align), align)]);
    (total, total_align)
}

macro_rules! of {
    ($t:ty) => {
        (size_of::<$t>(), align_of::<$t>())
    };
}

macro_rules! struct_layout {
    ($test:ident, $ty:ident { $($field:ident: $fty:ty),+ $(,)? }) => {
        #[test]
        fn $test() {
            // The field list is complete and its types are the type's own.
            let _ = |t: &$ty| {
                let $ty { $($field: _),+ } = t;
            };
            $(let _: fn(&$ty) -> &$fty = |t| &t.$field;)+
            let (size, align, offsets) = c_struct(&[$(of!($fty)),+]);
            assert_eq!(size_of::<$ty>(), size, "size of {}", stringify!($ty));
            assert_eq!(align_of::<$ty>(), align, "alignment of {}", stringify!($ty));
            let actual = [$(offset_of!($ty, $field)),+];
            assert_eq!(actual.as_slice(), offsets.as_slice(), "field offsets of {}", stringify!($ty));
        }
    };
}

macro_rules! enum_layout {
    ($test:ident, $ty:ident { $($variant:ident),+ $(,)? }) => {
        #[test]
        fn $test() {
            assert_eq!(size_of::<$ty>(), size_of::<c_int>(), "size of {}", stringify!($ty));
            assert_eq!(align_of::<$ty>(), align_of::<c_int>(), "alignment of {}", stringify!($ty));
            let mut number: c_int = 0;
            $(
                assert_eq!($ty::$variant as c_int, number, "number of {}::{}", stringify!($ty), stringify!($variant));
                number += 1;
            )+
            let _ = number;
        }
    };
}

macro_rules! tagged_layout {
    ($test:ident, $ty:ty, [$($payload:expr),+ $(,)?]) => {
        #[test]
        fn $test() {
            let (size, align) = c_tagged(&[$($payload),+]);
            assert_eq!(size_of::<$ty>(), size, "size of {}", stringify!($ty));
            assert_eq!(align_of::<$ty>(), align, "alignment of {}", stringify!($ty));
        }
    };
}

// ---- the helpers themselves ------------------------------------------------------------------

#[test]
fn the_c_rules_of_the_helpers() {
    // struct { u8 a; u32 b; u8 c; } is 12 bytes, 4 aligned, b at 4, c at 8.
    assert_eq!(c_struct(&[(1, 1), (4, 4), (1, 1)]), (12, 4, vec![0, 4, 8]));
    // struct { u64 a; u8 b; } is 16 bytes.
    assert_eq!(c_struct(&[(8, 8), (1, 1)]), (16, 8, vec![0, 8]));
    // a tagged union of a u8 and a u64 payload: tag at 0, union at 8.
    assert_eq!(c_tagged(&[(1, 1), (8, 8)]), (16, 8));
    // a tag with no payload at all
    assert_eq!(c_tagged(&[(0, 1)]), (1, 1));
}

// ---- structs ---------------------------------------------------------------------------------
struct_layout!(sync_error, SyncError { message: AzString, code: AzString, kind: SyncErrorKind, retry_after_seconds: u32, status: u16 });
struct_layout!(storage_object_info, StorageObjectInfo { path: AzString, size: u64, modified: OptionI64, etag: OptionString, is_folder: bool });
struct_layout!(storage_bytes, StorageBytes { size: u64, data: U8Vec });
struct_layout!(storage_list_page, StorageListPage { folders: StringVec, objects: StorageObjectInfoVec, next: OptionString });
struct_layout!(storage_put_options, StoragePutOptions { create_only: bool, if_match: OptionString });
struct_layout!(storage_s3_config, StorageS3Config { endpoint: AzString, region: AzString, bucket: AzString, path_style: bool, access_key_id: AzString, secret_access_key: AzString, session_token: OptionString });
struct_layout!(storage_retry_policy, StorageRetryPolicy { max_attempts: u32, base_delay_ms: u32, max_delay_ms: u32 });
struct_layout!(storage_sync_config, StorageSyncConfig { exclude: StringVec, parallel: u32, dry_run: bool, paused: bool, transfer_limit_bytes: OptionU64 });
struct_layout!(storage_file_version, StorageFileVersion { version_id: AzString, time: i64, size: u64, deleted: bool });
struct_layout!(storage_link, StorageLink { id: AzString, url: AzString, access: StorageLinkAccess, expires: OptionI64, created_by: AzString, downloads: u64, waiting: StringVec });
struct_layout!(storage_link_options, StorageLinkOptions { access: StorageLinkAccess, audience: StorageLinkAudience, people: StringVec, password: OptionString, not_before: OptionI64, expires: OptionI64, expires_after_open_seconds: u64, idle_seconds: u64, one_time: bool, max_downloads: u32, max_bytes: u64, max_devices: u16, max_upload_bytes: u64, preview_only: bool, allow_reshare: bool, watermark: bool, notify: StorageLinkNotify, open_log: bool, title: OptionString, message: OptionString });
struct_layout!(storage_space_member, StorageSpaceMember { name: AzString, role: StorageSpaceRole });
struct_layout!(storage_account_device, StorageAccountDevice { id: AzString, member: AzString, joined: i64, this_device: bool });
struct_layout!(storage_held_file, StorageHeldFile { id: AzString, path: AzString, size: u64, time: i64, member: AzString, link_id: OptionString, why: StorageHeldReason });
struct_layout!(storage_invitation, StorageInvitation { id: AzString, member: AzString, created_by: AzString, created: i64, expires: i64 });
struct_layout!(storage_log_line, StorageLogLine { number: u64, time: i64, member: AzString, text: AzString });
struct_layout!(storage_account_info, StorageAccountInfo { drive_id: AzString, name: AzString, tier: AzString, bytes_used: u64, bytes_quota: u64, member: AzString, locked_down: bool });
struct_layout!(storage_sync_plan, StorageSyncPlan { up_files: u64, up_bytes: u64, down_files: u64, down_bytes: u64 });
struct_layout!(storage_transfer_start, StorageTransferStart { path: AzString, upload: bool, bytes: u64 });
struct_layout!(storage_transfer_end, StorageTransferEnd { path: AzString, upload: bool, bytes: u64, error: OptionString });
struct_layout!(storage_sync_event_result, StorageSyncEventResult { event: StorageSyncEvent });
struct_layout!(storage_held_conflict, StorageHeldConflict { path: AzString, here: AzString, there: AzString, there_size: u64, there_device: AzString });
struct_layout!(storage_pause, StoragePause { reason: StoragePauseReason, since: i64, changes: u64, files: StringVec });
struct_layout!(storage_mass_delete, StorageMassDelete { here: bool, count: u64, of: u64, keys: StringVec });
struct_layout!(sync_problem, SyncProblem { code: SyncProblemCode, severity: SyncProblemSeverity, path: AzString, detail: AzString, since: i64, more: u64 });
struct_layout!(storage_file_entry, StorageFileEntry { path: AzString, state: StorageFileStateKind, size: u64, modified: i64, done: u64, total: u64, error: OptionString });
struct_layout!(storage_sync_report, StorageSyncReport { dry_run: bool, cancelled: bool, scanned: u64, files_up: u64, bytes_up: u64, files_down: u64, bytes_down: u64, deleted_here: u64, deleted_there: u64, unchanged: u64, folders_made: u64, folders_removed: u64, conflicts: StringVec, merged: StringVec, errors: StringVec, notes: StringVec, planned: StringVec, problems: SyncProblemVec, held: StorageHeldConflictVec, paused: OptionStoragePause, mass_delete: OptionStorageMassDelete, refused: OptionString });
struct_layout!(sync_status, SyncStatus { state: SyncFolderState, pending: u64, conflicts: u64, last_sync: OptionI64, error: OptionString, problems: u64 });
struct_layout!(storage_verify_report, StorageVerifyReport { checked: u64, mismatched: StringVec, healed: StringVec, unread: StringVec, changed: StringVec });
struct_layout!(storage_remove_report, StorageRemoveReport { removed: u64, failed: StringVec });
struct_layout!(storage_get_report, StorageGetReport { path: AzString, local_path: AzString, bytes: u64 });
struct_layout!(storage_progress, StorageProgress { path: AzString, done: u64, total: OptionU64 });
struct_layout!(storage_list_request, StorageListRequest { prefix: AzString, delimiter: OptionString, continuation: OptionString, max_keys: u32, refresh: bool });
struct_layout!(storage_get_range, StorageGetRange { path: AzString, start: u64, end: OptionU64 });
struct_layout!(storage_drive_put, StorageDrivePut { path: AzString, data: U8Vec });
struct_layout!(storage_drive_put_file, StorageDrivePutFile { path: AzString, local_path: AzString });
struct_layout!(storage_drive_put_if, StorageDrivePutIf { path: AzString, data: U8Vec, create_only: bool, if_match: OptionString });
struct_layout!(storage_copy, StorageCopy { from: AzString, to: AzString });
struct_layout!(storage_drive_callback, StorageDriveCallback { cb: StorageDriveCallbackType, ctx: OptionRefAny });

// ---- enums without data ----------------------------------------------------------------------

enum_layout!(sync_error_kind_enum, SyncErrorKind { InvalidName, NotFound, InvalidRange, Denied, Locked, KeyRefused, Service, Transport, Io, Protocol, Unsupported, InvalidConfig, Conflict, NotArrived, Corrupt, Cancelled, LimitExceeded, SignInAgain, Other });
enum_layout!(storage_link_access_enum, StorageLinkAccess { ReadOnly, ReadWrite });
enum_layout!(storage_link_audience_enum, StorageLinkAudience { Anyone, SignedIn, SpaceMembers, People, Approval });
enum_layout!(storage_link_notify_enum, StorageLinkNotify { Never, FirstOpen, EveryOpen });
enum_layout!(storage_space_role_enum, StorageSpaceRole { Viewer, Editor, Manager, Uploader });
enum_layout!(storage_held_reason_enum, StorageHeldReason { SenderMayNotSend, LinkHadEnded });
enum_layout!(sync_mode_enum, SyncMode { TwoWay, UploadOnly });
enum_layout!(sync_folder_state_enum, SyncFolderState { Idle, Syncing, Paused, Stopped, NeedsAttention });
enum_layout!(sync_resolution_enum, SyncResolution { KeepMine, TakeTheirs, KeepBoth });
enum_layout!(sync_problem_severity_enum, SyncProblemSeverity { Error, Warning });
enum_layout!(sync_problem_code_enum, SyncProblemCode { SymlinkSkipped, SpecialFile, BadName, BadRemoteName, InvalidHere, Portability, DisplayRisk, NameCollision, TypeConflict, ThroughLink, LinkRefused, MountPoint, Hardlink, Unreadable, ChangedDuringSync, Settling, SaveInProgress, Locked, TooLarge, DiskReserve, DiskFull, QuotaExceeded, Transient, RateLimited, RemoteOffline, SignInNeeded, UpdateNeeded, RemoteEntryUnreadable, RemoteIndexUnreadable, RemoteRollback, ServerRestored, HashMismatch, DecompressionBomb, MassDeleteHeld, LoopFrozen, DeletedElsewhereKept, RootMissing, RootReplaced, StateReset, IgnoreChange, RenamedToInvalid, Busy, IoError, ConflictHeld, UploadsPaused, HeldBack, ServerMoved, ReadOnly, XattrsNotSynced, WatchLimited, Unchecked, Other });
enum_layout!(storage_file_state_kind_enum, StorageFileStateKind { CloudOnly, Downloading, Uploading, OnDevice, OnDeviceEncrypted, Pinned, Conflict, Error });
enum_layout!(storage_pause_reason_enum, StoragePauseReason { Burst, Encryption });

// ---- enums with data and the result types ----------------------------------------------------

tagged_layout!(
    storage_sync_event,
    StorageSyncEvent,
    [of!(StorageSyncPlan), of!(StorageTransferStart), of!(StorageTransferEnd)]
);
tagged_layout!(
    storage_drive_request,
    StorageDriveRequest,
    [
        of!(StorageListRequest),
        of!(AzString),
        of!(StorageGetRange),
        of!(StorageDrivePut),
        of!(AzString),
        of!(AzString),
        of!(StorageDrivePutFile),
        of!(StorageDrivePutIf),
        of!(StorageCopy),
        of!(StorageCopy),
        of!(AzString),
        of!(AzString)
    ]
);
tagged_layout!(
    storage_drive_reply,
    StorageDriveReply,
    [of!(StorageListPage), of!(U8Vec), (0, 1), of!(StorageObjectInfo), of!(SyncError), (0, 1)]
);
tagged_layout!(result_void, ResultVoidSyncError, [(0, 1), of!(SyncError)]);
tagged_layout!(result_object_info, ResultStorageObjectInfoSyncError, [of!(StorageObjectInfo), of!(SyncError)]);
tagged_layout!(result_bytes, ResultStorageBytesSyncError, [of!(StorageBytes), of!(SyncError)]);
tagged_layout!(result_list_page, ResultStorageListPageSyncError, [of!(StorageListPage), of!(SyncError)]);
tagged_layout!(result_get_report, ResultStorageGetReportSyncError, [of!(StorageGetReport), of!(SyncError)]);
tagged_layout!(result_remove_report, ResultStorageRemoveReportSyncError, [of!(StorageRemoveReport), of!(SyncError)]);
tagged_layout!(result_link, ResultStorageLinkSyncError, [of!(StorageLink), of!(SyncError)]);
tagged_layout!(result_space_member_vec, ResultStorageSpaceMemberVecSyncError, [of!(StorageSpaceMemberVec), of!(SyncError)]);
tagged_layout!(result_account_device_vec, ResultStorageAccountDeviceVecSyncError, [of!(StorageAccountDeviceVec), of!(SyncError)]);
tagged_layout!(result_held_file_vec, ResultStorageHeldFileVecSyncError, [of!(StorageHeldFileVec), of!(SyncError)]);
tagged_layout!(result_invitation_vec, ResultStorageInvitationVecSyncError, [of!(StorageInvitationVec), of!(SyncError)]);
tagged_layout!(result_log_line_vec, ResultStorageLogLineVecSyncError, [of!(StorageLogLineVec), of!(SyncError)]);
tagged_layout!(result_account_info, ResultStorageAccountInfoSyncError, [of!(StorageAccountInfo), of!(SyncError)]);
tagged_layout!(result_sync_report, ResultStorageSyncReportSyncError, [of!(StorageSyncReport), of!(SyncError)]);
tagged_layout!(result_verify_report, ResultStorageVerifyReportSyncError, [of!(StorageVerifyReport), of!(SyncError)]);
tagged_layout!(result_string_vec, ResultStringVecSyncError, [of!(StringVec), of!(SyncError)]);
tagged_layout!(result_string, ResultStringSyncError, [of!(AzString), of!(SyncError)]);
tagged_layout!(option_sync_event, OptionStorageSyncEvent, [(0, 1), of!(StorageSyncEvent)]);
tagged_layout!(option_pause, OptionStoragePause, [(0, 1), of!(StoragePause)]);
tagged_layout!(option_mass_delete, OptionStorageMassDelete, [(0, 1), of!(StorageMassDelete)]);
tagged_layout!(option_sync_report, OptionStorageSyncReport, [(0, 1), of!(StorageSyncReport)]);
tagged_layout!(option_sync_event_result, OptionStorageSyncEventResult, [(0, 1), of!(StorageSyncEventResult)]);

// The seven handles are a pointer and a flag, the same two fields as `Db` and `IrohEndpoint`.
struct_layout!(client_handle, SyncClient { ptr: *mut core::ffi::c_void, run_destructor: bool });
struct_layout!(drive_handle, StorageDrive { ptr: *mut core::ffi::c_void, run_destructor: bool });
struct_layout!(space_handle, StorageSpace { ptr: *mut core::ffi::c_void, run_destructor: bool });
struct_layout!(log_handle, StorageLog { ptr: *mut core::ffi::c_void, run_destructor: bool });
struct_layout!(shared_link_handle, StorageSharedLink { ptr: *mut core::ffi::c_void, run_destructor: bool });
struct_layout!(folder_handle, SyncFolder { ptr: *mut core::ffi::c_void, run_destructor: bool });
struct_layout!(cancel_handle, StorageCancel { ptr: *mut core::ffi::c_void, run_destructor: bool });
