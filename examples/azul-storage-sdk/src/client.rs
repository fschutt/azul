//! `SyncClient`: the connection to the storage service, and the spaces behind it.

use std::{path::PathBuf, sync::Arc};

use azul_css::{AzString, StringVec};

use crate::{
    backend::{check_space_name, Backend, FolderBackend},
    convert::strings,
    handle::handle,
    limits,
    seams::Seams,
    space::StorageSpace,
    types::{StorageAccountInfo, SyncError, SyncErrorKind},
};

pub(crate) struct ClientInner {
    pub(crate) seams: Seams,
    backend: Arc<dyn Backend>,
}

handle!(
    /// The connection to the storage service. Make it with `connect`, open spaces with
    /// `open_space`. Every call blocks: run it on a worker thread in a program with a window.
    SyncClient,
    ClientInner
);

azul_css::impl_result!(SyncClient, SyncError, ResultSyncClientSyncError, copy = false, clone = false, [Debug, Clone]);
azul_css::impl_result!(StorageSpace, SyncError, ResultStorageSpaceSyncError, copy = false, clone = false, [Debug, Clone]);

/// The folder a `folder:` service names.
fn folder_of(service: &str) -> Option<PathBuf> {
    service.strip_prefix("folder:").filter(|p| !p.is_empty()).map(PathBuf::from)
}

impl SyncClient {
    /// Connects to `service` with `login`, with the host's `seams`.
    ///
    /// A service is a host name, or `folder:<path>` for a folder that stands in for it. A host
    /// name needs the network seam, which this build does not have yet: the call answers
    /// `Unsupported` and says so.
    ///
    /// # Errors
    ///
    /// `LimitExceeded` for a text over its cap, `InvalidConfig` for an empty service or login,
    /// `Unsupported` for a service this build cannot reach.
    pub fn connect_with(seams: Seams, service: &str, login: &str) -> Result<SyncClient, SyncError> {
        limits::text("the service", service, limits::LOGIN_BYTES_MAX)?;
        limits::text("the login", login, limits::LOGIN_BYTES_MAX)?;
        if service.trim().is_empty() || login.trim().is_empty() {
            return Err(SyncError::new(
                SyncErrorKind::InvalidConfig,
                "a service and a login are needed",
            ));
        }
        let root = folder_of(service).or_else(|| seams.service_folder.clone());
        match root {
            Some(root) => Ok(SyncClient::wrap(ClientInner {
                seams,
                backend: Arc::new(FolderBackend::new(root)),
            })),
            None => Err(SyncError::new(
                SyncErrorKind::Unsupported,
                format!("this build cannot reach {service} yet: the sign-in is not wired in"),
            )),
        }
    }

    /// Joins an account with the code another device made with `invite`.
    ///
    /// # Errors
    ///
    /// As `connect_with`; and `InvalidConfig` for a code that is not a join code.
    pub fn join_with(seams: Seams, service: &str, join_code: &str) -> Result<SyncClient, SyncError> {
        limits::text("the join code", join_code, limits::LOGIN_BYTES_MAX)?;
        azcloud_kit::JoinCode::decode(join_code).map_err(|e| {
            SyncError::new(SyncErrorKind::InvalidConfig, format!("this is not a join code: {e}"))
        })?;
        SyncClient::connect_with(seams, service, join_code)
    }

    fn parts(&self) -> Result<&ClientInner, SyncError> {
        self.inner().ok_or_else(|| SyncError::empty_handle("client"))
    }

    /// Opens the space `name`.
    ///
    /// # Errors
    ///
    /// `NotFound` when there is no such space, `InvalidName` for a name that is not one word.
    pub fn open_space(&self, name: AzString) -> Result<StorageSpace, SyncError> {
        let inner = self.parts()?;
        let drive = inner.backend.space(name.as_str(), false)?;
        Ok(StorageSpace::over(drive, name.as_str(), inner.seams.clone()))
    }

    /// Makes the space `name`, or opens it when it exists.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a name that is not one word, and what the service says.
    pub fn create_space(&self, name: AzString) -> Result<StorageSpace, SyncError> {
        let inner = self.parts()?;
        let drive = inner.backend.space(name.as_str(), true)?;
        Ok(StorageSpace::over(drive, name.as_str(), inner.seams.clone()))
    }

    /// The names of the spaces.
    ///
    /// # Errors
    ///
    /// What the service says.
    pub fn list_spaces(&self) -> Result<StringVec, SyncError> {
        Ok(strings(self.parts()?.backend.spaces()?))
    }

    /// A code that lets another device join this account.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a service that does not invite.
    pub fn invite(&self) -> Result<AzString, SyncError> {
        Ok(AzString::from(self.parts()?.backend.invite()?))
    }

    /// What the account says of itself.
    ///
    /// # Errors
    ///
    /// What the service says.
    pub fn info(&self) -> Result<StorageAccountInfo, SyncError> {
        self.parts()?.backend.info()
    }

    /// Locks the account down: every device but this one is refused until the lockdown is
    /// cancelled with the recovery code.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a service that does not lock down.
    pub fn lockdown(&self) -> Result<(), SyncError> {
        self.parts()?.backend.lockdown()
    }

    /// Cancels a lockdown with the recovery code.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a service that does not lock down.
    pub fn lockdown_cancel(&self, recovery_code: AzString) -> Result<(), SyncError> {
        limits::text("the recovery code", recovery_code.as_str(), limits::LOGIN_BYTES_MAX)?;
        self.parts()?.backend.lockdown_cancel(recovery_code.as_str())
    }

    /// Checks a space name without a client.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a name that is not one word.
    pub fn check_space_name(name: &str) -> Result<(), SyncError> {
        check_space_name(name)
    }
}
