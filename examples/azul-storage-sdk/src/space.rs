//! `StorageSpace`: a drive and a prefix. Every storage verb of the command line `azdrive` is a
//! method of it.
//!
//! In version 1 a space is the files below one folder of a drive. Members, roles and logs come
//! with the service's space model; their methods answer `Unsupported` and say so.

use std::{path::Path, sync::Arc};

use azul_css::{corety::OptionString, AzString, U8Vec};
use azul_storage::{
    verbs::{self, Control, GetOptions, PutOptions},
    ByteRange, Drive, ListRequest,
};

use crate::{
    cancel::StorageCancel,
    convert::{objects, strings},
    folder::SyncFolder,
    handle::handle,
    limits,
    seams::Seams,
    types::*,
};

pub(crate) struct SpaceInner {
    pub(crate) drive: Arc<dyn Drive>,
    pub(crate) name: String,
    pub(crate) seams: Seams,
}

handle!(
    /// A part of the storage with its own files: a drive and a prefix. Put and get files, list,
    /// delete, link and sync folders with it. Every call blocks.
    StorageSpace,
    SpaceInner
);

azul_css::impl_result!(StorageLog, SyncError, ResultStorageLogSyncError, copy = false, clone = false, [Debug, Clone]);

pub(crate) struct LogInner;

handle!(
    /// An append-only log in a space. Planned: `open_log` answers `Unsupported` in version 1.
    StorageLog,
    LogInner
);

impl StorageLog {
    /// Appends a line to the log.
    ///
    /// # Errors
    ///
    /// Always `Unsupported` in version 1.
    pub fn append(&self, _line: AzString) -> Result<(), SyncError> {
        Err(SyncError::unsupported("a log"))
    }
}

fn control<'a>(cancel: Option<&'a StorageCancel>) -> Control<'a> {
    match cancel.and_then(StorageCancel::flag) {
        Some(flag) => Control::none().with_cancel(flag),
        None => Control::none(),
    }
}

impl StorageSpace {
    /// A space over an engine drive. For the host's own glue and for `StorageDrive.space`.
    #[must_use]
    pub fn over(drive: Arc<dyn Drive>, name: &str, seams: Seams) -> StorageSpace {
        StorageSpace::wrap(SpaceInner { drive, name: name.to_string(), seams })
    }

    fn parts(&self) -> Result<&SpaceInner, SyncError> {
        self.inner().ok_or_else(|| SyncError::empty_handle("space"))
    }

    /// The name of the space.
    #[must_use]
    pub fn name(&self) -> AzString {
        AzString::from(self.parts().map_or_else(|_| String::new(), |p| p.name.clone()))
    }

    /// Puts the file at `local_path` under `path`.
    ///
    /// # Errors
    ///
    /// `NotFound` for a missing file, `InvalidName` for a path the space refuses, and what the
    /// drive says.
    pub fn put_file(&self, local_path: AzString, path: AzString) -> Result<StorageObjectInfo, SyncError> {
        self.put_file_with(local_path, path, StoragePutOptions::default(), StorageCancel::default())
    }

    /// Puts the file at `local_path` under `path`, with `options`, and stops when `cancel` is set.
    ///
    /// # Errors
    ///
    /// As `put_file`; `Conflict` when the options say not to replace; `Cancelled`.
    pub fn put_file_with(
        &self,
        local_path: AzString,
        path: AzString,
        options: StoragePutOptions,
        cancel: StorageCancel,
    ) -> Result<StorageObjectInfo, SyncError> {
        let parts = self.parts()?;
        limits::local_path("the local path", local_path.as_str())?;
        limits::space_path("the path", path.as_str())?;
        let options = PutOptions {
            create_only: options.create_only,
            if_match: match options.if_match {
                OptionString::Some(tag) => Some(tag.as_str().to_string()),
                OptionString::None => None,
            },
        };
        let report = verbs::put_file(
            parts.drive.as_ref(),
            Path::new(local_path.as_str()),
            path.as_str(),
            &options,
            &control(Some(&cancel)),
        )?;
        Ok(StorageObjectInfo {
            path: AzString::from(report.path),
            size: report.bytes,
            modified: crate::error::time(None),
            etag: crate::error::text(report.etag),
            is_folder: false,
        })
    }

    /// Puts `data` under `path`. For small files; at most 256 MiB.
    ///
    /// # Errors
    ///
    /// `LimitExceeded` for more than the cap, and as `put_file`.
    pub fn put(&self, path: AzString, data: U8Vec) -> Result<StorageObjectInfo, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let report = verbs::put_bytes(parts.drive.as_ref(), path.as_str(), data.as_ref(), &PutOptions::default())?;
        Ok(StorageObjectInfo {
            path: AzString::from(report.path),
            size: report.bytes,
            modified: crate::error::time(None),
            etag: crate::error::text(report.etag),
            is_folder: false,
        })
    }

    /// Reads the file at `path` into memory. At most 256 MiB: a bigger file is read with `get_file`
    /// or `read_range`.
    ///
    /// # Errors
    ///
    /// `NotFound`, `LimitExceeded`, and what the drive says.
    pub fn get(&self, path: AzString) -> Result<StorageBytes, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let bytes = verbs::get_bytes(parts.drive.as_ref(), path.as_str(), None)?;
        Ok(StorageBytes { size: bytes.len() as u64, data: bytes.into() })
    }

    /// Downloads the file at `path` into `local_path`. A folder as `local_path` takes the file
    /// under its name. An existing file is not replaced.
    ///
    /// # Errors
    ///
    /// `NotFound`, `Conflict` for an existing local file, `Cancelled`, and what the drive says.
    pub fn get_file(&self, path: AzString, local_path: AzString) -> Result<StorageGetReport, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        limits::local_path("the local path", local_path.as_str())?;
        let report = verbs::get_file(
            parts.drive.as_ref(),
            path.as_str(),
            Path::new(local_path.as_str()),
            &GetOptions::default(),
            &Control::none(),
        )?;
        Ok(StorageGetReport {
            path: AzString::from(report.path),
            local_path: AzString::from(report.local),
            bytes: report.bytes,
        })
    }

    /// Reads `length` bytes of the file at `path` from `offset`. A range that ends past the file
    /// is cut to it.
    ///
    /// # Errors
    ///
    /// `InvalidRange` for a range that starts outside the file, `NotFound`, `LimitExceeded` for
    /// more than 256 MiB.
    pub fn read_range(&self, path: AzString, offset: u64, length: u64) -> Result<StorageBytes, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        azul_storage::key::check_key(path.as_str())?;
        if path.as_str().ends_with('/') {
            return Err(SyncError::new(
                SyncErrorKind::InvalidName,
                format!("\"{}\" is a folder: a range is read from a file", path.as_str()),
            ));
        }
        let size = parts.drive.head(path.as_str())?.size;
        if offset > size || (offset == size && size > 0) {
            return Err(SyncError::new(
                SyncErrorKind::InvalidRange,
                format!("the range starts at byte {offset}, and the file has {size} bytes"),
            ));
        }
        let end = offset.saturating_add(length).min(size);
        let wanted = end - offset;
        if wanted > limits::BYTES_MAX as u64 {
            return Err(SyncError::limit(format!(
                "{wanted} bytes is over the {} bytes one call holds in memory; read a smaller range or use get_file",
                limits::BYTES_MAX
            )));
        }
        let bytes = if wanted == 0 {
            Vec::new()
        } else {
            parts.drive.get_range(path.as_str(), ByteRange::new(offset, Some(end - 1)))?
        };
        Ok(StorageBytes { size: bytes.len() as u64, data: bytes.into() })
    }

    /// What the space says of the file or folder at `path`. A folder ends with `/`.
    ///
    /// # Errors
    ///
    /// `NotFound`.
    pub fn head(&self, path: AzString) -> Result<StorageObjectInfo, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        Ok(verbs::head(parts.drive.as_ref(), path.as_str())?.into())
    }

    /// Every file below `prefix`, at any depth. At most a million entries: a bigger listing
    /// answers `LimitExceeded` and is read with `list_page`.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a prefix the space refuses, `LimitExceeded`.
    pub fn list(&self, prefix: AzString) -> Result<StorageObjectInfoVec, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the prefix", prefix.as_str())?;
        let listing = verbs::list(parts.drive.as_ref(), prefix.as_str(), true, limits::LIST_ENTRIES_MAX)?;
        if listing.truncated {
            return Err(SyncError::limit(format!(
                "there are more than {} files below \"{}\"; read them page by page with list_page",
                limits::LIST_ENTRIES_MAX,
                prefix.as_str()
            )));
        }
        Ok(objects(listing.entries))
    }

    /// One page of the folders and files directly below `prefix`. `continuation` is the `next` of
    /// the page before, or none for the first page. `max_keys` is the page size; 0 is the default.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a prefix the space refuses.
    pub fn list_page(
        &self,
        prefix: AzString,
        continuation: OptionString,
        max_keys: u32,
    ) -> Result<StorageListPage, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the prefix", prefix.as_str())?;
        let mut request = ListRequest::folder(prefix.as_str());
        if let OptionString::Some(token) = continuation {
            limits::text("the continuation", token.as_str(), limits::PATH_BYTES_MAX * 4)?;
            request.continuation = Some(token.as_str().to_string());
        }
        if max_keys > 0 {
            request.max_keys = max_keys.min(10_000);
        }
        Ok(parts.drive.list(&request)?.into())
    }

    /// Deletes the file at `path`.
    ///
    /// # Errors
    ///
    /// `NotFound` for a file that is not there.
    pub fn delete(&self, path: AzString) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        if path.as_str().ends_with('/') {
            return Err(SyncError::new(
                SyncErrorKind::InvalidName,
                format!("\"{}\" is a folder: use delete_folder", path.as_str()),
            ));
        }
        verbs::remove(parts.drive.as_ref(), path.as_str(), false, &Control::none())?;
        Ok(())
    }

    /// Deletes the folder at `path` and everything below it.
    ///
    /// # Errors
    ///
    /// `InvalidName` for the root; what the drive says to the listing. A file that could not be
    /// deleted is named in `failed` and the rest goes on.
    pub fn delete_folder(&self, path: AzString) -> Result<StorageRemoveReport, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        if path.as_str().trim_matches('/').is_empty() {
            return Err(SyncError::new(
                SyncErrorKind::InvalidName,
                "the root of a space is not deleted with delete_folder: delete its files or its folders",
            ));
        }
        let folder = if path.as_str().ends_with('/') { path.as_str().to_string() } else { format!("{}/", path.as_str()) };
        let report = verbs::remove(parts.drive.as_ref(), &folder, true, &Control::none())?;
        let failed = report.failed.into_iter().map(|f| format!("{}: {}", f.path, f.message)).collect();
        Ok(StorageRemoveReport { removed: report.removed, failed: strings(failed) })
    }

    /// Copies the file `from` to `to`.
    ///
    /// # Errors
    ///
    /// `NotFound` for a missing source.
    pub fn copy(&self, from: AzString, to: AzString) -> Result<(), SyncError> {
        self.two_paths(&from, &to, |drive, from, to| drive.copy(from, to))
    }

    /// Moves the file or folder `from` to `to`.
    ///
    /// # Errors
    ///
    /// `NotFound` for a missing source, `Conflict` when `to` is taken.
    pub fn rename(&self, from: AzString, to: AzString) -> Result<(), SyncError> {
        self.two_paths(&from, &to, |drive, from, to| drive.rename(from, to))
    }

    fn two_paths(
        &self,
        from: &AzString,
        to: &AzString,
        call: impl FnOnce(&dyn Drive, &str, &str) -> Result<(), azul_storage::DriveError>,
    ) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::space_path("the first path", from.as_str())?;
        limits::space_path("the second path", to.as_str())?;
        Ok(call(parts.drive.as_ref(), from.as_str(), to.as_str())?)
    }

    /// Makes the folder `path`.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a name the space refuses.
    pub fn create_folder(&self, path: AzString) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let folder = if path.as_str().ends_with('/') { path.as_str().to_string() } else { format!("{}/", path.as_str()) };
        Ok(parts.drive.create_folder(&folder)?)
    }

    /// The stored versions of the file at `path`, newest first.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a space whose drive keeps no versions.
    pub fn versions(&self, path: AzString) -> Result<StorageFileVersionVec, SyncError> {
        self.parts()?;
        limits::space_path("the path", path.as_str())?;
        Err(SyncError::unsupported("the versions of a file on a drive that keeps none"))
    }

    /// Puts the version `version_id` of the file at `path` back.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a space whose drive keeps no versions.
    pub fn restore_version(&self, path: AzString, version_id: AzString) -> Result<StorageObjectInfo, SyncError> {
        self.parts()?;
        limits::space_path("the path", path.as_str())?;
        limits::text("the version id", version_id.as_str(), limits::PATH_BYTES_MAX)?;
        Err(SyncError::unsupported("restoring a version on a drive that keeps none"))
    }

    /// Puts the file at `path` back as it was at `time`, Unix seconds.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a space whose drive keeps no versions.
    pub fn restore_as_of(&self, path: AzString, time: i64) -> Result<StorageObjectInfo, SyncError> {
        self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let _ = time;
        Err(SyncError::unsupported("restoring a time on a drive that keeps no versions"))
    }

    /// A link to the file at `path`.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a space without an account behind it, and for read-write links.
    pub fn create_link(&self, path: AzString, access: StorageLinkAccess) -> Result<StorageLink, SyncError> {
        self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let _ = access;
        Err(SyncError::unsupported("a link on a space without an account"))
    }

    /// The links made for this space.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a space without an account behind it.
    pub fn links(&self) -> Result<StorageLinkVec, SyncError> {
        self.parts()?;
        Err(SyncError::unsupported("the links of a space without an account"))
    }

    /// Revokes the link `id`.
    ///
    /// # Errors
    ///
    /// `Unsupported`: a link ends by itself when its time is over.
    pub fn revoke_link(&self, id: AzString) -> Result<(), SyncError> {
        let _ = id;
        Err(SyncError::unsupported("revoking a link"))
    }

    /// Opens the log `name`. Planned.
    ///
    /// # Errors
    ///
    /// Always `Unsupported` in version 1.
    pub fn open_log(&self, name: AzString) -> Result<StorageLog, SyncError> {
        let _ = name;
        Err(SyncError::unsupported("a log"))
    }

    /// Gives `principal` the role `role` in this space. Planned.
    ///
    /// # Errors
    ///
    /// Always `Unsupported` in version 1.
    pub fn grant(&self, principal: AzString, role: StorageSpaceRole) -> Result<(), SyncError> {
        let _ = (principal, role);
        Err(SyncError::unsupported("a grant"))
    }

    /// Takes the role of `principal` away. Planned.
    ///
    /// # Errors
    ///
    /// Always `Unsupported` in version 1.
    pub fn revoke(&self, principal: AzString) -> Result<(), SyncError> {
        let _ = principal;
        Err(SyncError::unsupported("a revoke"))
    }

    /// Pairs the folder `local_path` of this device with `path` in the space. In version 1 the
    /// files of the pairing are kept in the sync engine's own layout, so `list` and `get` do not
    /// show them under their names.
    ///
    /// # Errors
    ///
    /// `InvalidName`, `LimitExceeded`, `Io`.
    pub fn add_sync_folder(&self, local_path: AzString, path: AzString, mode: SyncMode) -> Result<SyncFolder, SyncError> {
        self.add_sync_folder_with(local_path, path, mode, StorageSyncConfig::default())
    }

    /// Pairs the folder `local_path` with `path` in the space, with `config`.
    ///
    /// # Errors
    ///
    /// As `add_sync_folder`.
    pub fn add_sync_folder_with(
        &self,
        local_path: AzString,
        path: AzString,
        mode: SyncMode,
        config: StorageSyncConfig,
    ) -> Result<SyncFolder, SyncError> {
        let parts = self.parts()?;
        SyncFolder::open(parts, local_path.as_str(), path.as_str(), mode, config)
    }

    /// What a pass of the pairing would do now: the same plan, nothing moved.
    ///
    /// # Errors
    ///
    /// As `add_sync_folder`, and what the plan fails with.
    pub fn estimate(&self, local_path: AzString, path: AzString, mode: SyncMode) -> Result<StorageSyncReport, SyncError> {
        let folder = self.add_sync_folder(local_path, path, mode)?;
        folder.estimate()
    }
}
