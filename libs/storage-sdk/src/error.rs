//! The one error of the SDK: how the engine's errors become a `SyncError`.

use azul_core::json::OptionI64;
use azul_css::{AzString, corety::OptionString};

use crate::types::{SyncError, SyncErrorKind};

impl SyncError {
    /// An error of `kind` with a message and nothing from a service.
    #[must_use]
    pub fn new(kind: SyncErrorKind, message: impl Into<String>) -> SyncError {
        SyncError {
            kind,
            message: AzString::from(message.into()),
            status: 0,
            code: AzString::from(String::new()),
            retry_after_seconds: 0,
        }
    }

    /// The error of a handle that holds nothing.
    #[must_use]
    pub fn empty_handle(what: &str) -> SyncError {
        SyncError::new(
            SyncErrorKind::InvalidConfig,
            format!("this {what} was not made: it holds nothing"),
        )
    }

    /// A call this version does not have yet. The message says which.
    #[must_use]
    pub fn unsupported(what: &str) -> SyncError {
        SyncError::new(SyncErrorKind::Unsupported, format!("{what} is not supported yet"))
    }

    /// The error of a library built without the storage module.
    #[must_use]
    pub fn no_engine() -> SyncError {
        SyncError::new(
            SyncErrorKind::Unsupported,
            "this library was built without the storage module",
        )
    }

    /// A size or a count over its cap. The message names the cap.
    #[must_use]
    pub fn limit(message: impl Into<String>) -> SyncError {
        SyncError::new(SyncErrorKind::LimitExceeded, message)
    }

    /// Whether the call may work when tried again.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(self.kind, SyncErrorKind::Transport | SyncErrorKind::NotArrived)
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message.as_str())
    }
}

impl std::error::Error for SyncError {}

#[cfg(feature = "engine")]
mod engine {
    use azcloud_kit::error::CloudError;
    use azul_css::AzString;
    use azul_storage::verbs::{OpsError, OpsErrorKind};
    use azul_storage::DriveError;

    use crate::types::{SyncError, SyncErrorKind};

    fn kind_of_ops(kind: OpsErrorKind) -> SyncErrorKind {
        match kind {
            OpsErrorKind::Usage => SyncErrorKind::InvalidName,
            OpsErrorKind::TryLater => SyncErrorKind::Transport,
            OpsErrorKind::Denied => SyncErrorKind::Denied,
            OpsErrorKind::NotFound => SyncErrorKind::NotFound,
            OpsErrorKind::Conflict => SyncErrorKind::Conflict,
            OpsErrorKind::StorageFull => SyncErrorKind::Service,
            OpsErrorKind::Unsupported => SyncErrorKind::Unsupported,
            OpsErrorKind::Io => SyncErrorKind::Io,
            OpsErrorKind::Cancelled => SyncErrorKind::Cancelled,
            OpsErrorKind::Integrity => SyncErrorKind::Corrupt,
            OpsErrorKind::Limit => SyncErrorKind::LimitExceeded,
            OpsErrorKind::Other => SyncErrorKind::Other,
        }
    }

    impl From<OpsError> for SyncError {
        fn from(error: OpsError) -> SyncError {
            SyncError {
                kind: kind_of_ops(error.kind),
                message: AzString::from(error.message),
                status: error.status.unwrap_or(0),
                code: AzString::from(error.code.unwrap_or_default()),
                retry_after_seconds: error.retry_after.map_or(0, |s| u32::try_from(s).unwrap_or(u32::MAX)),
            }
        }
    }

    impl From<DriveError> for SyncError {
        fn from(error: DriveError) -> SyncError {
            let kind = match &error {
                DriveError::InvalidKey { .. } => SyncErrorKind::InvalidName,
                DriveError::NotFound { .. } => SyncErrorKind::NotFound,
                DriveError::InvalidRange { .. } => SyncErrorKind::InvalidRange,
                DriveError::Denied { .. } => SyncErrorKind::Denied,
                DriveError::Locked { .. } => SyncErrorKind::Locked,
                DriveError::KeyRefused { .. } => SyncErrorKind::KeyRefused,
                DriveError::Service(_) => SyncErrorKind::Service,
                DriveError::Transport(_) => SyncErrorKind::Transport,
                DriveError::Io(_) => SyncErrorKind::Io,
                DriveError::Protocol(_) => SyncErrorKind::Protocol,
                DriveError::Unsupported(_) => SyncErrorKind::Unsupported,
                DriveError::InvalidConfig(_) => SyncErrorKind::InvalidConfig,
                DriveError::Conflict { .. } => SyncErrorKind::Conflict,
                DriveError::NotArrived { .. } => SyncErrorKind::NotArrived,
                DriveError::Corrupt { .. } => SyncErrorKind::Corrupt,
                DriveError::Cancelled => SyncErrorKind::Cancelled,
            };
            let mut out = SyncError::from(OpsError::from(error));
            out.kind = kind;
            out
        }
    }

    impl From<CloudError> for SyncError {
        fn from(error: CloudError) -> SyncError {
            let sign_in = error.is_sign_in();
            let mut out = SyncError::from(OpsError::from(error));
            if sign_in {
                out.kind = SyncErrorKind::SignInAgain;
            }
            out
        }
    }

    impl From<std::io::Error> for SyncError {
        fn from(error: std::io::Error) -> SyncError {
            SyncError::from(OpsError::from(error))
        }
    }
}

/// A Unix time as the optional time of the types.
#[allow(dead_code)]
pub(crate) fn time(seconds: Option<u64>) -> OptionI64 {
    match seconds {
        Some(s) => OptionI64::Some(i64::try_from(s).unwrap_or(i64::MAX)),
        None => OptionI64::None,
    }
}

/// An optional string as the optional string of the types.
#[allow(dead_code)]
pub(crate) fn text(value: Option<String>) -> OptionString {
    match value {
        Some(s) => OptionString::Some(AzString::from(s)),
        None => OptionString::None,
    }
}
