//! A custom drive: a `Drive` whose every call is a request to the host's callback.
//!
//! The requests and replies are in `callbacks`. This file turns the engine's calls into requests
//! and the host's replies into the engine's answers. What the host says is checked before the
//! engine sees it: every name in a listing is a name a drive may have and begins as it was asked for, a page and an answer stay
//! within their caps, and a reply of the wrong kind is a `Protocol` error, never a crash.
//!
//! The engine calls a drive from several threads. With `serial` the calls take turns, so a host
//! callback need not be thread-safe. A callback must not call the SDK on the same drive: with
//! `serial` that waits for itself.

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use azul_core::{json::OptionI64, refany::RefAny};
use azul_css::{corety::OptionU64, AzString, U8Vec};
use azul_storage::{
    ctl::Ctl, key, limits::Limit, ops, transfer::ProgressReader, ByteRange, Drive, DriveError,
    ListPage, ListRequest, ObjectInfo, Precondition, ServiceError,
};

use crate::{
    callbacks::{
        StorageCopy, StorageDriveCallback, StorageDrivePut, StorageDrivePutFile, StorageDrivePutIf,
        StorageDriveReply, StorageDriveRequest, StorageGetRange, StorageListRequest,
    },
    error::text,
    handles::StorageDrive,
    limits,
    seams::Seams,
    types::{StorageListPage, StorageObjectInfo, SyncError, SyncErrorKind},
};

/// The most bytes of one answer of a custom drive: what the SDK moves through memory in one call.
const ANSWER_BYTES_MAX: u64 = limits::BYTES_MAX as u64;

/// A drive that asks the host.
pub(crate) struct CallbackDrive {
    data: RefAny,
    callback: StorageDriveCallback,
    /// Held for the length of a call when the host asked for calls to take turns.
    turn: Option<Mutex<()>>,
}

impl CallbackDrive {
    pub(crate) fn new(data: RefAny, callback: StorageDriveCallback, serial: bool) -> CallbackDrive {
        CallbackDrive { data, callback, turn: serial.then(|| Mutex::new(())) }
    }

    /// One request to the host. A host that is not there answers with an error that says so.
    fn ask(&self, request: StorageDriveRequest) -> StorageDriveReply {
        let _turn = self.turn.as_ref().map(|turn| turn.lock().unwrap_or_else(PoisonError::into_inner));
        self.callback.invoke(self.data.clone(), request)
    }
}

impl StorageDrive {
    /// A drive whose files the host keeps: every call becomes a request to `callback`, which
    /// answers it. With `serial` the calls take turns, so `callback` need not be thread-safe.
    /// For the host's own glue; the C API has `custom`.
    #[must_use]
    pub fn custom_with(seams: Seams, data: RefAny, callback: StorageDriveCallback, serial: bool) -> StorageDrive {
        StorageDrive::over(Arc::new(CallbackDrive::new(data, callback, serial)), seams)
    }
}

// ---- what the host says, as the engine's errors ----------------------------------------------

/// The engine's error for an error the host answered. `key` is the name the call was about.
fn drive_error(error: &SyncError, key: &str) -> DriveError {
    let message = error.message.as_str().to_string();
    match error.kind {
        SyncErrorKind::InvalidName => DriveError::InvalidKey {
            key: key.to_string(),
            reason: "the custom drive does not take this name",
        },
        SyncErrorKind::NotFound => DriveError::NotFound { key: key.to_string() },
        SyncErrorKind::InvalidRange => DriveError::InvalidRange { key: key.to_string() },
        SyncErrorKind::Denied | SyncErrorKind::Locked | SyncErrorKind::KeyRefused => {
            DriveError::Denied { message }
        }
        SyncErrorKind::Service => DriveError::service(ServiceError {
            status: error.status,
            code: error.code.as_str().to_string(),
            message,
            retry_after: (error.retry_after_seconds > 0).then_some(u64::from(error.retry_after_seconds)),
            ..ServiceError::default()
        }),
        SyncErrorKind::Transport => DriveError::Transport(message),
        SyncErrorKind::Io => DriveError::Io(message),
        SyncErrorKind::Protocol => DriveError::Protocol(message),
        SyncErrorKind::Unsupported => DriveError::Unsupported(message),
        SyncErrorKind::InvalidConfig => DriveError::InvalidConfig(message),
        SyncErrorKind::Conflict => DriveError::Conflict { key: key.to_string() },
        SyncErrorKind::NotArrived => {
            DriveError::NotArrived { key: key.to_string(), what: "a file of the custom drive" }
        }
        SyncErrorKind::Corrupt => DriveError::Corrupt { key: key.to_string(), reason: message },
        SyncErrorKind::Cancelled => DriveError::Cancelled,
        // The engine has no such kinds. The message keeps what the host said.
        SyncErrorKind::LimitExceeded | SyncErrorKind::SignInAgain | SyncErrorKind::Other => {
            DriveError::Protocol(message)
        }
    }
}

fn reply_name(reply: &StorageDriveReply) -> &'static str {
    match reply {
        StorageDriveReply::Listed(_) => "Listed",
        StorageDriveReply::Bytes(_) => "Bytes",
        StorageDriveReply::Stored => "Stored",
        StorageDriveReply::Info(_) => "Info",
        StorageDriveReply::Failed(_) => "Failed",
        StorageDriveReply::Unsupported => "Unsupported",
    }
}

/// The error for a reply that is not the one the request wants: the host's own error, "not done
/// this way", or a reply of the wrong kind.
fn failure(reply: &StorageDriveReply, asked: &str, key: &str) -> DriveError {
    match reply {
        StorageDriveReply::Failed(error) => drive_error(error, key),
        StorageDriveReply::Unsupported => {
            DriveError::Unsupported(format!("the custom drive does not do {asked}"))
        }
        other => DriveError::Protocol(format!(
            "the custom drive answered {} to {asked}",
            reply_name(other)
        )),
    }
}

/// Whether a reply says "not done this way": an optional request then takes the engine's own way.
fn is_unsupported(reply: &StorageDriveReply) -> bool {
    matches!(reply, StorageDriveReply::Unsupported)
}

// ---- what the host says, as the engine's data ------------------------------------------------

fn time_of(option: OptionI64) -> Option<u64> {
    match option {
        OptionI64::Some(seconds) => u64::try_from(seconds).ok(),
        OptionI64::None => None,
    }
}

fn object_of(info: &StorageObjectInfo) -> ObjectInfo {
    ObjectInfo {
        key: info.path.as_str().to_string(),
        size: info.size,
        modified: time_of(info.modified.clone()),
        etag: match &info.etag {
            azul_css::corety::OptionString::Some(tag) => Some(tag.as_str().to_string()),
            azul_css::corety::OptionString::None => None,
        },
    }
}

fn refused(error: &SyncError) -> DriveError {
    DriveError::Protocol(error.message.as_str().to_string())
}

/// A page the host listed, as the engine's page. A name that is not one a drive may have, or a
/// page past its cap, is refused whole.
fn page_of(page: &StorageListPage) -> Result<ListPage, DriveError> {
    let folders = page.folders.as_ref();
    let objects = page.objects.as_ref();
    limits::count("a page of the custom drive", folders.len().saturating_add(objects.len()), limits::PATHS_MAX)
        .map_err(|e| refused(&e))?;
    let mut out = ListPage { folders: Vec::with_capacity(folders.len()), objects: Vec::with_capacity(objects.len()), next: None };
    for folder in folders {
        let name = folder.as_str();
        let bare = name.strip_suffix('/').unwrap_or("");
        if bare.is_empty() || key::check_key(bare).is_err() {
            return Err(DriveError::Protocol(format!(
                "the custom drive listed \"{name}\" as a folder: a folder name is a name and a /"
            )));
        }
        out.folders.push(name.to_string());
    }
    for info in objects {
        let name = info.path.as_str();
        // A folder that was made is an empty object whose name ends in `/`, as in a bucket.
        let bare = name.strip_suffix('/').unwrap_or(name);
        if bare.is_empty() || key::check_key(bare).is_err() {
            return Err(DriveError::Protocol(format!(
                "the custom drive listed \"{name}\": that is not a name a drive may have"
            )));
        }
        out.objects.push(object_of(info));
    }
    out.next = match &page.next {
        azul_css::corety::OptionString::Some(token) => Some(token.as_str().to_string()),
        azul_css::corety::OptionString::None => None,
    };
    Ok(out)
}

/// Bytes the host answered, within the cap.
fn bytes_of(key: &str, bytes: &U8Vec) -> Result<Vec<u8>, DriveError> {
    let slice = bytes.as_ref();
    Limit::new("an answer of the custom drive", ANSWER_BYTES_MAX).check_object(key, slice.len() as u64)?;
    Ok(slice.to_vec())
}

/// A name of this drive, as the host is asked for it.
fn name(key: &str) -> AzString {
    AzString::from(key.to_string())
}

impl Drive for CallbackDrive {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        let reply = self.ask(StorageDriveRequest::List(StorageListRequest {
            prefix: name(&request.prefix),
            delimiter: text(request.delimiter.clone()),
            continuation: text(request.continuation.clone()),
            max_keys: request.max_keys,
            refresh: request.refresh,
        }));
        match &reply {
            StorageDriveReply::Listed(page) => page_of(page)?.only_under(&request.prefix),
            other => Err(failure(other, "List", &request.prefix)),
        }
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        match &self.ask(StorageDriveRequest::Get(name(key))) {
            StorageDriveReply::Bytes(bytes) => bytes_of(key, bytes),
            other => Err(failure(other, "Get", key)),
        }
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let end = match range.end {
            Some(end) => OptionU64::Some(end),
            None => OptionU64::None,
        };
        let reply = self.ask(StorageDriveRequest::GetRange(StorageGetRange {
            path: name(key),
            start: range.start,
            end,
        }));
        match &reply {
            StorageDriveReply::Bytes(bytes) => {
                let got = bytes_of(key, bytes)?;
                // The host may not answer more than was asked for.
                if let Some(end) = range.end {
                    let most = end.saturating_sub(range.start).saturating_add(1);
                    if got.len() as u64 > most {
                        return Err(DriveError::Protocol(format!(
                            "the custom drive answered {} bytes of \"{key}\" to a range of {most}",
                            got.len()
                        )));
                    }
                }
                Ok(got)
            }
            other => Err(failure(other, "GetRange", key)),
        }
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        let reply = self.ask(StorageDriveRequest::Put(StorageDrivePut {
            path: name(key),
            data: U8Vec::from(bytes.to_vec()),
        }));
        match &reply {
            StorageDriveReply::Stored => Ok(()),
            other => Err(failure(other, "Put", key)),
        }
    }

    fn delete(&self, key: &str) -> Result<(), DriveError> {
        match &self.ask(StorageDriveRequest::Delete(name(key))) {
            StorageDriveReply::Stored => Ok(()),
            other => Err(failure(other, "Delete", key)),
        }
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        match &self.ask(StorageDriveRequest::Head(name(key))) {
            StorageDriveReply::Info(info) => Ok(object_of(info)),
            other => Err(failure(other, "Head", key)),
        }
    }

    // The optional requests. A host that answers `Unsupported` gets what the trait does.

    fn put_file(&self, key: &str, path: &Path, ctl: &dyn Ctl) -> Result<u64, DriveError> {
        if ctl.cancelled() {
            return Err(DriveError::Cancelled);
        }
        let Some(local) = path.to_str() else {
            return Err(DriveError::Io(format!("the path {} is not text", path.display())));
        };
        let reply = self.ask(StorageDriveRequest::PutFile(StorageDrivePutFile {
            path: name(key),
            local_path: name(local),
        }));
        match &reply {
            StorageDriveReply::Info(info) => {
                ctl.bytes(info.size);
                Ok(info.size)
            }
            other if is_unsupported(other) => {
                let mut file = std::fs::File::open(path)?;
                let mut reader = ProgressReader::new(&mut file, ctl);
                self.put_from(key, &mut reader)
            }
            other => Err(failure(other, "PutFile", key)),
        }
    }

    fn conditional_writes(&self) -> bool {
        // The host is asked. A host that does not answer `PutIf` fails the calls that need it
        // with `Unsupported` and a message that names the request.
        true
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>, DriveError> {
        let (create_only, if_match) = match condition {
            Precondition::Absent => (true, azul_css::corety::OptionString::None),
            Precondition::Matches(tag) => (false, azul_css::corety::OptionString::Some(name(tag))),
        };
        let reply = self.ask(StorageDriveRequest::PutIf(StorageDrivePutIf {
            path: name(key),
            data: U8Vec::from(bytes.to_vec()),
            create_only,
            if_match,
        }));
        match &reply {
            StorageDriveReply::Stored => Ok(None),
            StorageDriveReply::Info(info) => Ok(object_of(info).etag),
            other => Err(failure(other, "PutIf", key)),
        }
    }

    fn copy(&self, from: &str, to: &str) -> Result<(), DriveError> {
        let reply = self.ask(StorageDriveRequest::Copy(StorageCopy { from: name(from), to: name(to) }));
        match &reply {
            StorageDriveReply::Stored => Ok(()),
            other if is_unsupported(other) => {
                if let Some(folder) = [from, to].into_iter().find(|k| k.ends_with('/')) {
                    return Err(DriveError::InvalidKey {
                        key: folder.to_string(),
                        reason: "a folder is copied object by object",
                    });
                }
                let bytes = self.get(from)?;
                self.put(to, &bytes)
            }
            other => Err(failure(other, "Copy", from)),
        }
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), DriveError> {
        let reply = self.ask(StorageDriveRequest::Rename(StorageCopy { from: name(from), to: name(to) }));
        match &reply {
            StorageDriveReply::Stored => Ok(()),
            other if is_unsupported(other) => ops::rename_by_copy(self, from, to),
            other => Err(failure(other, "Rename", from)),
        }
    }

    fn create_folder(&self, prefix: &str) -> Result<(), DriveError> {
        ops::check_folder(prefix)?;
        match &self.ask(StorageDriveRequest::CreateFolder(name(prefix))) {
            StorageDriveReply::Stored => Ok(()),
            other if is_unsupported(other) => self.put(prefix, &[]),
            other => Err(failure(other, "CreateFolder", prefix)),
        }
    }

    fn delete_folder(&self, prefix: &str) -> Result<(), DriveError> {
        match &self.ask(StorageDriveRequest::DeleteFolder(name(prefix))) {
            StorageDriveReply::Stored => Ok(()),
            other if is_unsupported(other) => ops::delete_by_listing(self, prefix),
            other => Err(failure(other, "DeleteFolder", prefix)),
        }
    }
}
