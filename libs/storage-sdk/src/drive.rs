//! `StorageDrive`: a place bytes live in. A folder, a bucket, or a part of another drive.

use std::{fs, path::Path, sync::Arc};

use azcloud_kit::sync::retry::{Gate, RetryPolicy, RetryingDrive};
use azul_css::AzString;
use azul_storage::{
    s3::{Credentials, S3Config, S3Drive},
    Drive, LocalDrive, ScopedDrive,
};

use crate::{
    limits,
    seams::Seams,
    handles::{StorageDrive, StorageSpace},
    types::{StorageRetryPolicy, StorageS3Config, SyncError, SyncErrorKind},
};

pub(crate) struct DriveInner {
    pub(crate) drive: Arc<dyn Drive>,
    pub(crate) seams: Seams,
}


/// Whether nobody on the way reads what goes to `endpoint`: it is encrypted, or does not leave this computer.
fn is_private(endpoint: &str) -> bool {
    let http = endpoint.trim().get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"));
    let here = |host: &str| host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    !http || azul_storage::trust::host_of_url(endpoint.trim()).is_some_and(|host| here(&host))
}

impl StorageDrive {
    /// A drive over an engine drive. For the host's own glue.
    #[must_use]
    pub fn over(drive: Arc<dyn Drive>, seams: Seams) -> StorageDrive {
        StorageDrive::wrap(DriveInner { drive, seams })
    }

    fn parts(&self) -> Result<&DriveInner, SyncError> {
        self.inner().ok_or_else(|| SyncError::empty_handle("drive"))
    }

    /// A folder on this computer as a drive. The folder is made when it does not exist.
    ///
    /// # Errors
    ///
    /// `InvalidName` for an empty path, `LimitExceeded` for a path over its cap, `Io` when the
    /// folder cannot be made.
    pub fn local_with(seams: Seams, path: &str) -> Result<StorageDrive, SyncError> {
        limits::local_path("the path of the folder", path)?;
        fs::create_dir_all(Path::new(path))?;
        Ok(StorageDrive::over(Arc::new(LocalDrive::new(path)), seams))
    }

    /// An S3-compatible bucket as a drive.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a setting the drive refuses (no region, a bucket name that is not
    /// one), and `Unsupported` when the host has no network seam.
    pub fn s3_with(seams: Seams, config: &StorageS3Config) -> Result<StorageDrive, SyncError> {
        for (what, value) in [
            ("the endpoint", config.endpoint.as_str()),
            ("the region", config.region.as_str()),
            ("the bucket", config.bucket.as_str()),
            ("the access key id", config.access_key_id.as_str()),
            ("the secret access key", config.secret_access_key.as_str()),
        ] {
            limits::text(what, value, limits::LOGIN_BYTES_MAX)?;
        }
        if !is_private(config.endpoint.as_str()) {
            return Err(SyncError::new(
                SyncErrorKind::InvalidConfig,
                "the address of a bucket begins with https://. Without it files and session tokens travel readable: http:// is \
                 for a server on this computer",
            ));
        }
        let Some(transports) = seams.transports.as_ref() else {
            return Err(SyncError::new(
                SyncErrorKind::Unsupported,
                "this build has no network: a bucket cannot be reached",
            ));
        };
        let mut credentials = Credentials::new(config.access_key_id.as_str(), config.secret_access_key.as_str());
        if let azul_css::corety::OptionString::Some(token) = &config.session_token {
            credentials = credentials.with_session_token(token.as_str());
        }
        let drive = S3Drive::new(
            S3Config {
                endpoint: config.endpoint.as_str().to_string(),
                region: config.region.as_str().to_string(),
                bucket: config.bucket.as_str().to_string(),
                path_style: config.path_style,
            },
            credentials,
            transports(),
        )?;
        Ok(StorageDrive::over(Arc::new(drive), seams))
    }

    /// The part of this drive below the folder `prefix`. A read-only scope refuses every write.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a prefix that is not a folder name.
    pub fn scoped(&self, prefix: AzString, read_only: bool) -> Result<StorageDrive, SyncError> {
        let inner = self.parts()?;
        limits::space_path("the prefix", prefix.as_str())?;
        let folder = match prefix.as_str() {
            "" => String::new(),
            p if p.ends_with('/') => p.to_string(),
            p => format!("{p}/"),
        };
        let scoped = ScopedDrive::new(Arc::clone(&inner.drive), &folder, !read_only)?;
        Ok(StorageDrive::over(Arc::new(scoped), inner.seams.clone()))
    }

    /// This drive, retrying a call that failed for now under `policy`.
    #[must_use]
    pub fn with_retries(&self, policy: StorageRetryPolicy) -> StorageDrive {
        let Ok(inner) = self.parts() else { return StorageDrive::default() };
        let attempts = policy.max_attempts.clamp(1, 20);
        let base = std::time::Duration::from_millis(u64::from(policy.base_delay_ms.max(1)));
        let ceiling = std::time::Duration::from_millis(u64::from(policy.max_delay_ms.max(policy.base_delay_ms).max(1)));
        let retrying = RetryingDrive {
            inner: Arc::clone(&inner.drive),
            policy: RetryPolicy { attempts, base, ceiling, max_wait: ceiling.saturating_mul(attempts) },
            gate: Arc::new(Gate::new()),
        };
        StorageDrive::over(Arc::new(retrying), inner.seams.clone())
    }

    /// A space in this drive: the folder `name`. The folder is made by the first write.
    ///
    /// # Errors
    ///
    /// `InvalidName` for a name that is not one word.
    pub fn space(&self, name: AzString) -> Result<StorageSpace, SyncError> {
        let inner = self.parts()?;
        crate::backend::check_space_name(name.as_str())?;
        let scoped = ScopedDrive::new(Arc::clone(&inner.drive), &format!("{}/", name.as_str()), true)?;
        Ok(StorageSpace::over(Arc::new(scoped), name.as_str(), inner.seams.clone()))
    }
}
