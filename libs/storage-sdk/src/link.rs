//! `StorageSharedLink`: a link that somebody else made, opened.

use std::{fs, io::Write, path::Path};

use azlin_space_kit::SharedLink;
use azul_css::{corety::OptionString, AzString};

use crate::{
    backend,
    client::open_link,
    handles::StorageSharedLink,
    limits,
    seams::Seams,
    types::*,
};

/// Where the keyring file keeps the random number a link counts this device by.
const DEVICE_TOKEN: &str = "azul-storage/link-device";

pub(crate) struct SharedLinkInner {
    link: SharedLink,
}

/// The random number of this device for links with a limit on devices. It says nothing about the
/// device, and each link gets another hash of it.
pub(crate) fn device_token(seams: &Seams) -> Result<[u8; 16], SyncError> {
    let keyring = backend::keyring(seams)?;
    let failed = |e: azul_storage::keyring::KeyringError| SyncError::new(SyncErrorKind::Io, e.to_string());
    let _held = keyring.hold(DEVICE_TOKEN).map_err(failed)?;
    if let Some(text) = keyring.get(DEVICE_TOKEN).map_err(failed)? {
        if let Some(id) = azul_storage::crypto::KeyId::from_hex(&text) {
            return Ok(id.0);
        }
    }
    let token = SharedLink::new_device_token()?;
    keyring.set(DEVICE_TOKEN, &azul_storage::crypto::KeyId(token).to_hex()).map_err(failed)?;
    Ok(token)
}

impl StorageSharedLink {
    pub(crate) fn over(link: SharedLink) -> StorageSharedLink {
        StorageSharedLink::wrap(SharedLinkInner { link })
    }

    /// Opens a link without an account, with the host's `seams`.
    ///
    /// # Errors
    ///
    /// As `SyncClient.open_link`; `Denied` for a link that asks the visitor to sign in.
    pub fn open_with(seams: Seams, url: AzString, password: OptionString, agree_to_log: bool) -> Result<StorageSharedLink, SyncError> {
        open_link(&seams, None, &url, &password, agree_to_log)
    }

    fn parts(&self) -> Result<&SharedLink, SyncError> {
        self.inner().map(|inner| &inner.link).ok_or_else(|| SyncError::empty_handle("link"))
    }

    fn text(&self, read: impl FnOnce(&SharedLink) -> Option<String>) -> AzString {
        AzString::from(self.parts().ok().and_then(read).unwrap_or_default())
    }

    /// The title, empty when it has none.
    #[must_use]
    pub fn title(&self) -> AzString {
        self.text(|link| link.title().map(str::to_string))
    }

    /// The message, empty when it has none.
    #[must_use]
    pub fn message(&self) -> AzString {
        self.text(|link| link.message().map(str::to_string))
    }

    /// The text a preview must show, empty when the maker asked for none.
    #[must_use]
    pub fn watermark(&self) -> AzString {
        self.text(SharedLink::watermark)
    }

    /// Whether the files may be shown and not saved.
    #[must_use]
    pub fn preview_only(&self) -> bool {
        self.parts().is_ok_and(SharedLink::preview_only)
    }

    /// Whether your program may offer to pass the link on.
    #[must_use]
    pub fn allow_reshare(&self) -> bool {
        self.parts().is_ok_and(SharedLink::allow_reshare)
    }

    /// Whether `put_file` adds files.
    #[must_use]
    pub fn takes_files(&self) -> bool {
        self.parts().is_ok_and(SharedLink::takes_files)
    }

    /// The files of the link.
    #[must_use]
    pub fn files(&self) -> StorageObjectInfoVec {
        let files = self.parts().map(SharedLink::files).unwrap_or_default();
        files
            .into_iter()
            .map(|file| StorageObjectInfo {
                path: AzString::from(file.name),
                size: file.size,
                modified: crate::error::time(None),
                etag: OptionString::None,
                is_folder: false,
            })
            .collect::<Vec<_>>()
            .into()
    }

    /// Reads the file `name` of the link into memory, to show it. A link that is `preview_only`
    /// allows this and not `get_file`.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is not in the link, `Denied` when the link has ended.
    pub fn get(&self, name: AzString) -> Result<StorageBytes, SyncError> {
        limits::space_path("the name", name.as_str())?;
        let bytes = self.parts()?.read(name.as_str())?;
        Ok(StorageBytes { size: bytes.len() as u64, data: bytes.into() })
    }

    /// Downloads the file `name` of the link into `local_path`. A folder as `local_path` takes the
    /// file under its name. An existing file is not replaced.
    ///
    /// # Errors
    ///
    /// As `get`; `Denied` for a link that is `preview_only`, `Conflict` for an existing file.
    pub fn get_file(&self, name: AzString, local_path: AzString) -> Result<StorageGetReport, SyncError> {
        limits::space_path("the name", name.as_str())?;
        limits::local_path("the local path", local_path.as_str())?;
        let mut to = Path::new(local_path.as_str()).to_path_buf();
        if to.is_dir() {
            // The name comes from somebody else: only its last part, and only when it is a plain one.
            let last = name.as_str().rsplit('/').next().unwrap_or_default();
            let safe = azul_storage::key::safe_file_name(last).ok_or_else(|| {
                SyncError::new(SyncErrorKind::InvalidName, format!("\"{last}\" cannot be the name of a file here"))
            })?;
            to.push(safe);
        }
        let exists = |to: &Path| SyncError::new(SyncErrorKind::Conflict, format!("{} exists and is not replaced", to.display()));
        if to.exists() {
            return Err(exists(&to));
        }
        let bytes = self.parts()?.download(name.as_str())?;
        let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(&to) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(exists(&to)),
            Err(e) => return Err(e.into()),
        };
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(StorageGetReport {
            path: name,
            local_path: AzString::from(to.to_string_lossy().into_owned()),
            bytes: bytes.len() as u64,
        })
    }

    /// Adds the file at `local_path` through a link that takes files: under `name` in the folder of
    /// the link, or as the new version of its one file. At most 255 MiB. The space has it when a
    /// device of a member has looked.
    ///
    /// # Errors
    ///
    /// `Denied` for a link that takes no files or has ended, `LimitExceeded` for a bigger file.
    pub fn put_file(&self, local_path: AzString, name: AzString) -> Result<(), SyncError> {
        let link = self.parts()?;
        limits::local_path("the local path", local_path.as_str())?;
        limits::space_path("the name", name.as_str())?;
        let size = fs::metadata(local_path.as_str())?.len();
        if size > azlin_space_kit::UPLOAD_MAX as u64 {
            return Err(SyncError::limit(format!(
                "{size} bytes is over the {} bytes one upload through a link has at most",
                azlin_space_kit::UPLOAD_MAX
            )));
        }
        Ok(link.upload(name.as_str(), &fs::read(local_path.as_str())?)?)
    }
}
