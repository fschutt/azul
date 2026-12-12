//! The engine's types as the types of the SDK. One function or `From` impl each; nothing here
//! has a side effect.

use azcloud_kit::{
    share::Link,
    sync::{
        guard::{Pause, PauseReason},
        problems::{Code, Problem, Severity},
        session::{FileState, Resolution, SyncStates},
        verify::VerifyReport,
        HeldConflict, MassDelete, SyncEvent, SyncReport,
    },
};
use azul_css::{corety::OptionU64, AzString, StringVec};
use azul_storage::{
    verbs::{Entry, Listing},
    ListPage, ObjectInfo,
};

use crate::{
    error::{text, time},
    types::*,
};

/// A list of strings as a `StringVec`.
pub(crate) fn strings(items: Vec<String>) -> StringVec {
    items.into_iter().map(AzString::from).collect::<Vec<_>>().into()
}

/// A count as a `u64`.
pub(crate) fn n(count: usize) -> u64 {
    count as u64
}

impl From<Entry> for StorageObjectInfo {
    fn from(entry: Entry) -> Self {
        StorageObjectInfo {
            path: AzString::from(entry.path),
            size: entry.size,
            modified: time(entry.modified),
            etag: text(entry.etag),
            is_folder: entry.is_folder,
        }
    }
}

impl From<ObjectInfo> for StorageObjectInfo {
    fn from(info: ObjectInfo) -> Self {
        Entry {
            path: info.key,
            size: info.size,
            modified: info.modified,
            etag: info.etag,
            is_folder: false,
        }
        .into()
    }
}

/// The entries of a listing as the list of the SDK.
pub(crate) fn objects(entries: Vec<Entry>) -> StorageObjectInfoVec {
    entries.into_iter().map(StorageObjectInfo::from).collect::<Vec<_>>().into()
}

impl From<Listing> for StorageObjectInfoVec {
    fn from(listing: Listing) -> Self {
        objects(listing.entries)
    }
}

impl From<ListPage> for StorageListPage {
    fn from(page: ListPage) -> Self {
        StorageListPage {
            folders: strings(page.folders),
            objects: page.objects.into_iter().map(StorageObjectInfo::from).collect::<Vec<_>>().into(),
            next: text(page.next),
        }
    }
}

impl From<Code> for SyncProblemCode {
    fn from(code: Code) -> Self {
        match code {
        Code::SymlinkSkipped => SyncProblemCode::SymlinkSkipped,
        Code::SpecialFile => SyncProblemCode::SpecialFile,
        Code::BadName => SyncProblemCode::BadName,
        Code::BadRemoteName => SyncProblemCode::BadRemoteName,
        Code::InvalidHere => SyncProblemCode::InvalidHere,
        Code::Portability => SyncProblemCode::Portability,
        Code::DisplayRisk => SyncProblemCode::DisplayRisk,
        Code::NameCollision => SyncProblemCode::NameCollision,
        Code::TypeConflict => SyncProblemCode::TypeConflict,
        Code::ThroughLink => SyncProblemCode::ThroughLink,
        Code::LinkRefused => SyncProblemCode::LinkRefused,
        Code::MountPoint => SyncProblemCode::MountPoint,
        Code::Hardlink => SyncProblemCode::Hardlink,
        Code::Unreadable => SyncProblemCode::Unreadable,
        Code::ChangedDuringSync => SyncProblemCode::ChangedDuringSync,
        Code::Settling => SyncProblemCode::Settling,
        Code::SaveInProgress => SyncProblemCode::SaveInProgress,
        Code::Locked => SyncProblemCode::Locked,
        Code::TooLarge => SyncProblemCode::TooLarge,
        Code::DiskReserve => SyncProblemCode::DiskReserve,
        Code::DiskFull => SyncProblemCode::DiskFull,
        Code::QuotaExceeded => SyncProblemCode::QuotaExceeded,
        Code::Transient => SyncProblemCode::Transient,
        Code::RateLimited => SyncProblemCode::RateLimited,
        Code::RemoteOffline => SyncProblemCode::RemoteOffline,
        Code::SignInNeeded => SyncProblemCode::SignInNeeded,
        Code::UpdateNeeded => SyncProblemCode::UpdateNeeded,
        Code::RemoteEntryUnreadable => SyncProblemCode::RemoteEntryUnreadable,
        Code::RemoteIndexUnreadable => SyncProblemCode::RemoteIndexUnreadable,
        Code::RemoteRollback => SyncProblemCode::RemoteRollback,
        Code::ServerRestored => SyncProblemCode::ServerRestored,
        Code::HashMismatch => SyncProblemCode::HashMismatch,
        Code::DecompressionBomb => SyncProblemCode::DecompressionBomb,
        Code::MassDeleteHeld => SyncProblemCode::MassDeleteHeld,
        Code::LoopFrozen => SyncProblemCode::LoopFrozen,
        Code::DeletedElsewhereKept => SyncProblemCode::DeletedElsewhereKept,
        Code::RootMissing => SyncProblemCode::RootMissing,
        Code::RootReplaced => SyncProblemCode::RootReplaced,
        Code::StateReset => SyncProblemCode::StateReset,
        Code::IgnoreChange => SyncProblemCode::IgnoreChange,
        Code::RenamedToInvalid => SyncProblemCode::RenamedToInvalid,
        Code::Busy => SyncProblemCode::Busy,
        Code::IoError => SyncProblemCode::IoError,
        Code::ConflictHeld => SyncProblemCode::ConflictHeld,
        Code::UploadsPaused => SyncProblemCode::UploadsPaused,
        Code::HeldBack => SyncProblemCode::HeldBack,
        Code::ServerMoved => SyncProblemCode::ServerMoved,
        Code::ReadOnly => SyncProblemCode::ReadOnly,
        Code::XattrsNotSynced => SyncProblemCode::XattrsNotSynced,
        Code::WatchLimited => SyncProblemCode::WatchLimited,
        Code::Unchecked => SyncProblemCode::Unchecked,
        Code::Other => SyncProblemCode::Other,
        }
    }
}

impl From<Severity> for SyncProblemSeverity {
    fn from(severity: Severity) -> Self {
        match severity {
            Severity::Error => SyncProblemSeverity::Error,
            Severity::Warning => SyncProblemSeverity::Warning,
        }
    }
}

impl From<&Problem> for SyncProblem {
    fn from(problem: &Problem) -> Self {
        SyncProblem {
            code: problem.code.into(),
            severity: problem.severity.into(),
            path: AzString::from(problem.key.clone()),
            detail: AzString::from(problem.detail.clone()),
            since: problem.since,
            more: problem.more,
        }
    }
}

pub(crate) fn problems(list: &[Problem]) -> SyncProblemVec {
    list.iter().map(SyncProblem::from).collect::<Vec<_>>().into()
}

impl From<&HeldConflict> for StorageHeldConflict {
    fn from(held: &HeldConflict) -> Self {
        StorageHeldConflict {
            path: AzString::from(held.key.clone()),
            here: AzString::from(held.here.clone()),
            there: AzString::from(held.there.clone()),
            there_size: held.there_size,
            there_device: AzString::from(held.there_device.clone()),
        }
    }
}

pub(crate) fn held(list: &[HeldConflict]) -> StorageHeldConflictVec {
    list.iter().map(StorageHeldConflict::from).collect::<Vec<_>>().into()
}

impl From<PauseReason> for StoragePauseReason {
    fn from(reason: PauseReason) -> Self {
        match reason {
            PauseReason::Burst => StoragePauseReason::Burst,
            PauseReason::Encryption => StoragePauseReason::Encryption,
        }
    }
}

impl From<&Pause> for StoragePause {
    fn from(pause: &Pause) -> Self {
        StoragePause {
            reason: pause.reason.into(),
            since: pause.since,
            changes: n(pause.changes),
            files: strings(pause.files.clone()),
        }
    }
}

impl From<&MassDelete> for StorageMassDelete {
    fn from(asked: &MassDelete) -> Self {
        StorageMassDelete {
            here: asked.here,
            count: n(asked.count),
            of: n(asked.of),
            keys: strings(asked.keys.clone()),
        }
    }
}

/// The `file_errors`, `trashed` pairs and the like as one line each: `name: why`.
fn pairs(list: &[(String, String)]) -> Vec<String> {
    list.iter().map(|(name, why)| format!("{name}: {why}")).collect()
}

impl From<&SyncReport> for StorageSyncReport {
    fn from(report: &SyncReport) -> Self {
        let mut errors = report.errors.clone();
        errors.extend(pairs(&report.file_errors));
        let mut notes = report.notes.clone();
        notes.extend(pairs(&report.skipped));
        StorageSyncReport {
            dry_run: report.dry_run,
            cancelled: report.cancelled,
            scanned: n(report.scanned),
            files_up: n(report.files_up),
            bytes_up: report.bytes_up,
            files_down: n(report.files_down),
            bytes_down: report.bytes_down,
            deleted_here: n(report.deleted_here),
            deleted_there: n(report.deleted_there),
            unchanged: n(report.unchanged),
            folders_made: n(report.folders_made),
            folders_removed: n(report.folders_removed),
            conflicts: strings(report.conflicts.clone()),
            merged: strings(report.merged.clone()),
            errors: strings(errors),
            notes: strings(notes),
            planned: strings(report.planned.clone()),
            problems: problems(&report.problems),
            held: held(&report.held),
            paused: report.paused.as_ref().map(StoragePause::from).into(),
            mass_delete: report.mass_delete.as_ref().map(StorageMassDelete::from).into(),
            refused: text(report.refused.clone()),
        }
    }
}

impl From<SyncEvent> for StorageSyncEvent {
    fn from(event: SyncEvent) -> Self {
        match event {
            SyncEvent::Planned { up_files, up_bytes, down_files, down_bytes } => {
                StorageSyncEvent::Planned(StorageSyncPlan {
                    up_files: n(up_files),
                    up_bytes,
                    down_files: n(down_files),
                    down_bytes,
                })
            }
            SyncEvent::Started { key, up, bytes } => StorageSyncEvent::Started(StorageTransferStart {
                path: AzString::from(key),
                upload: up,
                bytes,
            }),
            SyncEvent::Finished { key, up, bytes, error } => {
                StorageSyncEvent::Finished(StorageTransferEnd {
                    path: AzString::from(key),
                    upload: up,
                    bytes,
                    error: text(error),
                })
            }
        }
    }
}

impl From<SyncResolution> for Resolution {
    fn from(choice: SyncResolution) -> Self {
        match choice {
            SyncResolution::KeepMine => Resolution::KeepMine,
            SyncResolution::TakeTheirs => Resolution::TakeTheirs,
            SyncResolution::KeepBoth => Resolution::KeepBoth,
        }
    }
}

/// The files of a folder with their states, in path order.
pub(crate) fn file_entries(states: &SyncStates) -> StorageFileEntryVec {
    states
        .files
        .iter()
        .filter_map(|(path, record)| {
            let state = states.state_of(path)?;
            let (kind, done, total, error) = match state {
                FileState::CloudOnly => (StorageFileStateKind::CloudOnly, 0, 0, None),
                FileState::Downloading { done, total } => (StorageFileStateKind::Downloading, done, total, None),
                FileState::Uploading { done, total } => (StorageFileStateKind::Uploading, done, total, None),
                FileState::OnDevice => (StorageFileStateKind::OnDevice, 0, 0, None),
                FileState::OnDeviceEncrypted => (StorageFileStateKind::OnDeviceEncrypted, 0, 0, None),
                FileState::Pinned => (StorageFileStateKind::Pinned, 0, 0, None),
                FileState::Conflict => (StorageFileStateKind::Conflict, 0, 0, None),
                FileState::Error(why) => (StorageFileStateKind::Error, 0, 0, Some(why)),
            };
            Some(StorageFileEntry {
                path: AzString::from(path.clone()),
                state: kind,
                size: record.size,
                modified: record.modified,
                done,
                total,
                error: text(error),
            })
        })
        .collect::<Vec<_>>()
        .into()
}

impl From<&VerifyReport> for StorageVerifyReport {
    fn from(report: &VerifyReport) -> Self {
        let mut mismatched = report.mismatches.clone();
        mismatched.extend(report.rotted.iter().cloned());
        StorageVerifyReport {
            checked: n(report.checked),
            mismatched: strings(mismatched),
            healed: strings(report.healed.clone()),
            unread: strings(report.unread.clone()),
            changed: strings(report.changed.clone()),
        }
    }
}

impl From<&Link> for StorageLink {
    fn from(link: &Link) -> Self {
        StorageLink {
            id: AzString::from(link.key.clone()),
            url: AzString::from(link.url.clone()),
            access: StorageLinkAccess::ReadOnly,
            expires: crate::error::time(u64::try_from(link.expires_at).ok()),
        }
    }
}

/// An optional byte limit as the engine takes it.
pub(crate) fn limit(bytes: &OptionU64) -> Option<u64> {
    match bytes {
        OptionU64::Some(n) => Some(*n),
        OptionU64::None => None,
    }
}
