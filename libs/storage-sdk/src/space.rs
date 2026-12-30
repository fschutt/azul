//! `StorageSpace`: a drive and a prefix. Every storage verb of the command line `azdrive` is a
//! method of it.
//!
//! There are two kinds. A space of an account (`SyncClient.create_space`) is encrypted, has members
//! with roles, keeps versions, and makes links and logs: it is a space of azlin-space-kit. A part of a
//! drive (`StorageDrive.space`) is the files below one folder, as they are: the calls that need an
//! account answer `Unsupported` there and say so.

use std::{path::Path, sync::Arc};

use azlin_space_kit::{Audience, HeldFile, LinkInfo, LinkSettings, Notify, Role, Service, Space, Why};
use azul_css::{corety::OptionString, AzString, U8Vec};
use azul_storage::{
    crypto::Zeroizing,
    verbs::{self, Control, GetOptions, PutOptions},
    ByteRange, Drive, ListRequest,
};

use crate::{
    client::{of_service, seconds},
    convert::{objects, strings},
    handles::{StorageCancel, StorageLog, StorageSpace, SyncFolder},
    limits,
    seams::Seams,
    types::*,
};

/// What holds the files of a space.
#[derive(Clone)]
pub(crate) enum Holder {
    /// A folder of a drive.
    Plain(Arc<dyn Drive>),
    /// A space of an account.
    Kit { space: Arc<Space>, service: Service },
}

pub(crate) struct SpaceInner {
    pub(crate) holder: Holder,
    pub(crate) name: String,
    pub(crate) seams: Seams,
}

impl Holder {
    /// The drive as this member may use it now.
    pub(crate) fn drive(&self) -> Result<Arc<dyn Drive>, SyncError> {
        match self {
            Holder::Plain(drive) => Ok(Arc::clone(drive)),
            Holder::Kit { space, service } => space.drive().map_err(|e| of_service(service, e)),
        }
    }
}

impl SpaceInner {
    fn drive(&self) -> Result<Arc<dyn Drive>, SyncError> {
        self.holder.drive()
    }

    /// The space of an account, or `Unsupported` for a part of a drive.
    fn kit(&self, what: &str) -> Result<(&Space, &Service), SyncError> {
        match &self.holder {
            Holder::Kit { space, service } => Ok((space, service)),
            Holder::Plain(_) => Err(SyncError::new(
                SyncErrorKind::Unsupported,
                format!("{what} needs a space of an account: this one is a folder of a drive (open it with SyncClient)"),
            )),
        }
    }

    /// Runs a call of the kit on this space.
    fn on_kit<T>(&self, what: &str, call: impl FnOnce(&Space) -> azlin_space_kit::Result<T>) -> Result<T, SyncError> {
        let (space, service) = self.kit(what)?;
        call(space).map_err(|e| of_service(service, e))
    }
}

pub(crate) struct LogInner {
    space: Arc<Space>,
    service: Service,
    name: String,
}

impl StorageLog {
    fn parts(&self) -> Result<&LogInner, SyncError> {
        self.inner().ok_or_else(|| SyncError::empty_handle("log"))
    }

    /// Adds a line to the end of the log. Lines of several devices have one order for everybody.
    ///
    /// # Errors
    ///
    /// `LimitExceeded` for a line of more than 64 KiB, `Denied` for a viewer and for the log
    /// `audit`.
    pub fn append(&self, line: AzString) -> Result<(), SyncError> {
        let log = self.parts()?;
        limits::text("a line of a log", line.as_str(), limits::LOG_LINE_BYTES_MAX)?;
        log.space
            .log(&log.name)
            .and_then(|l| l.append(line.as_str()))
            .map(|_| ())
            .map_err(|e| of_service(&log.service, e))
    }

    /// The lines from the number `from` on (the first line is 1), at most `count` of them. An
    /// empty list is the end of the log.
    ///
    /// # Errors
    ///
    /// `Corrupt` for a line that was changed after it was written, `LimitExceeded` for more than
    /// 10,000 lines.
    pub fn read(&self, from: u64, count: u32) -> Result<StorageLogLineVec, SyncError> {
        let log = self.parts()?;
        if count > limits::LOG_LINES_MAX {
            return Err(SyncError::limit(format!("{count} lines is over the {} one call gives", limits::LOG_LINES_MAX)));
        }
        let lines = log
            .space
            .log(&log.name)
            .and_then(|l| l.read(from, count as usize))
            .map_err(|e| of_service(&log.service, e))?;
        Ok(lines
            .into_iter()
            .map(|line| StorageLogLine {
                number: line.number,
                time: i64::try_from(line.at).unwrap_or(i64::MAX),
                member: AzString::from(line.by),
                text: AzString::from(line.text),
            })
            .collect::<Vec<_>>()
            .into())
    }
}

fn role_of(role: StorageSpaceRole) -> Role {
    match role {
        StorageSpaceRole::Viewer => Role::Viewer,
        StorageSpaceRole::Editor => Role::Editor,
        StorageSpaceRole::Manager => Role::Manager,
        StorageSpaceRole::Uploader => Role::Uploader,
    }
}

fn of_role(role: Role) -> StorageSpaceRole {
    match role {
        Role::Viewer => StorageSpaceRole::Viewer,
        Role::Editor => StorageSpaceRole::Editor,
        Role::Manager => StorageSpaceRole::Manager,
        Role::Uploader => StorageSpaceRole::Uploader,
    }
}

fn optional(text: &OptionString) -> Option<String> {
    match text {
        OptionString::Some(text) => Some(text.as_str().to_string()),
        OptionString::None => None,
    }
}

/// The options of a link in the words of the kit. 0 stands for "no limit".
fn settings_of(options: &StorageLinkOptions) -> Result<LinkSettings, SyncError> {
    let people = options.people.as_ref();
    limits::count("the people of the link", people.len(), limits::PATHS_MAX)?;
    let audience = match options.audience {
        StorageLinkAudience::Anyone => Audience::Anyone,
        StorageLinkAudience::SignedIn => Audience::SignedIn,
        StorageLinkAudience::SpaceMembers => Audience::SpaceMembers,
        StorageLinkAudience::People => Audience::People(people.iter().map(|p| p.as_str().to_string()).collect()),
        StorageLinkAudience::Approval => Audience::Approval,
    };
    if !people.is_empty() && options.audience != StorageLinkAudience::People {
        return Err(SyncError::new(SyncErrorKind::InvalidConfig, "the names of people go with the audience People"));
    }
    Ok(LinkSettings {
        audience,
        password: optional(&options.password).map(Zeroizing::new),
        write: options.access == StorageLinkAccess::ReadWrite,
        not_before: seconds("the beginning of the link", &options.not_before)?,
        expires_at: seconds("the end of the link", &options.expires)?,
        expires_after_open: (options.expires_after_open_seconds > 0).then_some(options.expires_after_open_seconds),
        idle_expiry: (options.idle_seconds > 0).then_some(options.idle_seconds),
        one_time: options.one_time,
        max_downloads: (options.max_downloads > 0).then_some(options.max_downloads),
        max_bytes: (options.max_bytes > 0).then_some(options.max_bytes),
        max_devices: (options.max_devices > 0).then_some(options.max_devices),
        max_upload_bytes: (options.max_upload_bytes > 0).then_some(options.max_upload_bytes),
        preview_only: options.preview_only,
        allow_reshare: options.allow_reshare,
        watermark: options.watermark,
        notify: match options.notify {
            StorageLinkNotify::Never => Notify::Never,
            StorageLinkNotify::FirstOpen => Notify::FirstOpen,
            StorageLinkNotify::EveryOpen => Notify::EveryOpen,
        },
        open_log: options.open_log,
        title: optional(&options.title),
        message: optional(&options.message),
    })
}

fn link_of(link: LinkInfo) -> StorageLink {
    StorageLink {
        id: AzString::from(link.id),
        url: AzString::from(link.url.to_string()),
        access: if link.write { StorageLinkAccess::ReadWrite } else { StorageLinkAccess::ReadOnly },
        expires: crate::error::time(link.expires_at),
        created_by: AzString::from(link.by),
        downloads: link.downloads,
        waiting: strings(link.waiting),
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
        StorageSpace::wrap(SpaceInner { holder: Holder::Plain(drive), name: name.to_string(), seams })
    }

    /// A space of an account.
    pub(crate) fn of_kit(space: Arc<Space>, service: Service, seams: Seams) -> StorageSpace {
        let name = space.name().to_string();
        StorageSpace::wrap(SpaceInner { holder: Holder::Kit { space, service }, name, seams })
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
            parts.drive()?.as_ref(),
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
        let report = verbs::put_bytes(parts.drive()?.as_ref(), path.as_str(), data.as_ref(), &PutOptions::default())?;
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
        let bytes = verbs::get_bytes(parts.drive()?.as_ref(), path.as_str(), None)?;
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
            parts.drive()?.as_ref(),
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
        let size = parts.drive()?.head(path.as_str())?.size;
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
            parts.drive()?.get_range(path.as_str(), ByteRange::new(offset, Some(end - 1)))?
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
        Ok(verbs::head(parts.drive()?.as_ref(), path.as_str())?.into())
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
        let listing = verbs::list(parts.drive()?.as_ref(), prefix.as_str(), true, limits::LIST_ENTRIES_MAX)?;
        if listing.truncated {
            return Err(SyncError::limit(format!(
                "there are more than {} files below \"{}\"; read them page by page with list_page",
                limits::LIST_ENTRIES_MAX,
                prefix.as_str()
            )));
        }
        // An encrypted space lists its folders as entries of their own: a list is of files.
        Ok(objects(listing.entries.into_iter().filter(|entry| !entry.path.ends_with('/')).collect()))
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
        Ok(parts.drive()?.list(&request)?.into())
    }

    /// Deletes the file at `path`.
    ///
    /// # Errors
    ///
    /// `NotFound` for a file that is not there.
    pub fn delete_file(&self, path: AzString) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        if path.as_str().ends_with('/') {
            return Err(SyncError::new(
                SyncErrorKind::InvalidName,
                format!("\"{}\" is a folder: use delete_folder", path.as_str()),
            ));
        }
        verbs::remove(parts.drive()?.as_ref(), path.as_str(), false, &Control::none())?;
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
        let report = verbs::remove(parts.drive()?.as_ref(), &folder, true, &Control::none())?;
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
        Ok(call(parts.drive()?.as_ref(), from.as_str(), to.as_str())?)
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
        Ok(parts.drive()?.create_folder(&folder)?)
    }

    /// The stored versions of the file at `path`, newest first, and its deletes. The file need not
    /// exist now.
    ///
    /// # Errors
    ///
    /// `NotFound` for a path that was never a file here, `Unsupported` for a space that is a folder
    /// of a drive.
    pub fn versions(&self, path: AzString) -> Result<StorageFileVersionVec, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let versions = parts.on_kit("a list of versions", |space| space.versions(path.as_str()))?;
        Ok(versions
            .into_iter()
            .map(|v| StorageFileVersion {
                version_id: AzString::from(v.id),
                time: v.at,
                size: v.size,
                deleted: v.deleted,
            })
            .collect::<Vec<_>>()
            .into())
    }

    /// What a restored path is now.
    fn restored(&self, path: AzString) -> Result<StorageObjectInfo, SyncError> {
        if path.as_str().ends_with('/') {
            return Ok(StorageObjectInfo {
                path,
                size: 0,
                modified: crate::error::time(None),
                etag: OptionString::None,
                is_folder: true,
            });
        }
        self.head(path)
    }

    /// Makes the version `version_id` of the file at `path` the current one. The version it
    /// replaces stays in the history.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no version of this file, `Denied` for a member that does not
    /// write, `Unsupported` for a space that is a folder of a drive.
    pub fn restore_version(&self, path: AzString, version_id: AzString) -> Result<StorageObjectInfo, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        limits::text("the version id", version_id.as_str(), limits::PATH_BYTES_MAX)?;
        parts.on_kit("restoring a version", |space| space.restore_version(path.as_str(), version_id.as_str()))?;
        self.restored(path)
    }

    /// Puts the file or the folder (ending in `/`) at `path` back as it was at `time`, Unix
    /// seconds. In a folder, files made since go. What was there before stays in the history.
    ///
    /// # Errors
    ///
    /// `NotFound` when nothing was there at that time, and as `restore_version`.
    pub fn restore_as_of(&self, path: AzString, time: i64) -> Result<StorageObjectInfo, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        parts.on_kit("restoring a time", |space| space.restore_as_of(path.as_str(), time))?;
        self.restored(path)
    }

    /// A link to the file or the folder (ending in `/`) at `path`, for anyone who has it, without
    /// an end. A folder's link has the files that are in it now.
    ///
    /// # Errors
    ///
    /// `NotFound` for a path that is not there, `Denied` for a member that does not write,
    /// `Unsupported` for a space that is a folder of a drive.
    pub fn create_link(&self, path: AzString, access: StorageLinkAccess) -> Result<StorageLink, SyncError> {
        self.create_link_with(path, StorageLinkOptions::default().with_access(access))
    }

    /// `create_link` with options: who may open it, a password, an end, limits.
    ///
    /// # Errors
    ///
    /// As `create_link`; `InvalidConfig` names the options that do not go together.
    pub fn create_link_with(&self, path: AzString, options: StorageLinkOptions) -> Result<StorageLink, SyncError> {
        let parts = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let settings = settings_of(&options)?;
        parts.on_kit("a link", |space| space.create_link(path.as_str(), &settings)).map(link_of)
    }

    /// The links of this space that have not ended.
    ///
    /// # Errors
    ///
    /// As `create_link`.
    pub fn links(&self) -> Result<StorageLinkVec, SyncError> {
        let links = self.parts()?.on_kit("a list of links", Space::links)?;
        Ok(links.into_iter().map(link_of).collect::<Vec<_>>().into())
    }

    /// Ends the link `id` at once. Files that visitors sent before are taken in.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no link of this space, `Denied` for a member that neither made it
    /// nor manages the space.
    pub fn revoke_link(&self, id: AzString) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::text("the link id", id.as_str(), limits::PATH_BYTES_MAX)?;
        parts.on_kit("ending a link", |space| space.revoke_link(id.as_str()))
    }

    /// Lets the member `member`, who waits for it, open the link `id`.
    ///
    /// # Errors
    ///
    /// `NotFound` for a member that does not wait for this link.
    pub fn approve_link(&self, id: AzString, member: AzString) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::text("the link id", id.as_str(), limits::PATH_BYTES_MAX)?;
        limits::text("the member", member.as_str(), limits::PATH_BYTES_MAX)?;
        parts.on_kit("approving a link", |space| space.approve(id.as_str(), member.as_str()))
    }

    /// The files that a manager decides about, at most 1,000. They were sent to this space, and each says why it is not
    /// in it by itself: its sender may not send files here any more, or the link it came through had ended. Ask the
    /// sender before you take one in.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not manage the space.
    pub fn held_files(&self) -> Result<StorageHeldFileVec, SyncError> {
        let files = self.parts()?.on_kit("a list of held files", Space::held_files)?;
        let one = |file: HeldFile| StorageHeldFile {
            id: AzString::from(file.id),
            path: AzString::from(file.path),
            size: file.size,
            time: i64::try_from(file.at).unwrap_or(i64::MAX),
            member: AzString::from(file.by),
            link_id: file.link.map(AzString::from).into(),
            why: match file.why {
                Why::SenderMayNotSend => StorageHeldReason::SenderMayNotSend,
                Why::LinkHadEnded => StorageHeldReason::LinkHadEnded,
            },
        };
        Ok(files.into_iter().map(one).collect::<Vec<_>>().into())
    }

    /// Takes the held file `id` into the space. It replaces no file: when its path is taken it gets a number.
    ///
    /// # Errors
    ///
    /// `NotFound` when this file is not held any more, `Denied` as `held_files`.
    pub fn take_held_file(&self, id: AzString) -> Result<StorageObjectInfo, SyncError> {
        let parts = self.parts()?;
        limits::text("the id of the held file", id.as_str(), limits::PATH_BYTES_MAX)?;
        let path = parts.on_kit("taking a held file in", |space| space.take_held(id.as_str()))?;
        self.head(AzString::from(path.as_str())).map_err(|error| taken_in(&path, &error))
    }

    /// Deletes the held file `id` for good.
    ///
    /// # Errors
    ///
    /// As `take_held_file`.
    pub fn refuse_held_file(&self, id: AzString) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::text("the id of the held file", id.as_str(), limits::PATH_BYTES_MAX)?;
        parts.on_kit("refusing a held file", |space| space.refuse_held(id.as_str()))
    }

    /// Opens the log `name`. A log begins with its first line. The log `audit` is written by nobody:
    /// it says who did what with the members, the keys and the links of the space, for its
    /// managers.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for an empty name, `Denied` for a member that does not read, `Unsupported`
    /// for a space that is a folder of a drive.
    pub fn open_log(&self, name: AzString) -> Result<StorageLog, SyncError> {
        let parts = self.parts()?;
        limits::text("the name of the log", name.as_str(), limits::PATH_BYTES_MAX)?;
        parts.on_kit("a log", |space| space.log(name.as_str()).map(|_| ()))?;
        let Holder::Kit { space, service } = &parts.holder else {
            return Err(SyncError::empty_handle("space"));
        };
        Ok(StorageLog::wrap(LogInner {
            space: Arc::clone(space),
            service: service.clone(),
            name: name.as_str().to_string(),
        }))
    }

    /// The members of the space and their roles.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a space that is a folder of a drive.
    pub fn members(&self) -> Result<StorageSpaceMemberVec, SyncError> {
        let members = self.parts()?.on_kit("a list of members", Space::members)?;
        Ok(members
            .into_iter()
            .map(|m| StorageSpaceMember { name: AzString::from(m.name), role: of_role(m.role) })
            .collect::<Vec<_>>()
            .into())
    }

    /// Gives the member `principal` of the account the role `role` in this space, in place of the
    /// one it has.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member (`SyncClient.invite_member` makes one), `Denied` for a
    /// member that does not manage the space and for its last manager.
    pub fn grant(&self, principal: AzString, role: StorageSpaceRole) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::text("the member", principal.as_str(), limits::PATH_BYTES_MAX)?;
        parts.on_kit("a role", |space| space.grant(principal.as_str(), role_of(role)))
    }

    /// Takes the role of the member `principal` away. What it sent is taken in, then the space gets a new
    /// key: the member reads nothing that is written from now on. The links it made here end. When this
    /// device has no key of the space yet, or a member leaves by itself, nobody writes until a manager
    /// has opened the space.
    ///
    /// # Errors
    ///
    /// `NotFound` for a member without a role here, `Denied` when nobody who stays has the key of the
    /// space, and as `grant`.
    pub fn revoke(&self, principal: AzString) -> Result<(), SyncError> {
        let parts = self.parts()?;
        limits::text("the member", principal.as_str(), limits::PATH_BYTES_MAX)?;
        parts.on_kit("ending a role", |space| space.revoke(principal.as_str()).map(|_| ()))
    }

    /// Pairs the folder `local_path` of this device with `path` in the space. In a space of an
    /// account `list` and `get` show the files under their names; in a folder of a drive they are
    /// kept in the sync engine's own layout.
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

/// The error when a held file was taken in and the look at it failed. It says where the file is: a second call for the same id answers `NotFound`.
pub(crate) fn taken_in(path: &str, error: &SyncError) -> SyncError {
    let message = format!("The file is in the space, at \"{path}\". It cannot be shown now: {}", error.message.as_str());
    SyncError { message: AzString::from(message), ..error.clone() }
}
