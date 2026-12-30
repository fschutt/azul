//! The bucket that a link names, opened for the commands for people and scripts, and what its errors mean to them.
//!
//! The mails of a server do not go this way: see [`crate::mail`].

use std::{fs, path::Path};

use azul_storage::{AzlinError, Credentials, Drive, DriveError, S3Config, S3Drive};

use crate::{link::DriveLink, transport::UreqTransport};

/// An open drive.
pub trait Handle {
    fn drive(&self) -> &dyn Drive;
}

/// Opens the drive a link names.
pub trait Opener {
    /// # Errors
    ///
    /// A code (`link-bad:config`, `trust-unreadable`).
    fn open(
        &self,
        link: &DriveLink,
        credentials: Credentials,
        resume_dir: &Path,
    ) -> Result<Box<dyn Handle>, String>;
}

struct S3Handle(S3Drive);

impl Handle for S3Handle {
    fn drive(&self) -> &dyn Drive {
        &self.0
    }
}

/// The real thing: an S3-compatible bucket over HTTPS.
#[derive(Clone, Debug, Default)]
pub struct S3Opener {
    transport: UreqTransport,
}

impl Opener for S3Opener {
    fn open(
        &self,
        link: &DriveLink,
        credentials: Credentials,
        resume_dir: &Path,
    ) -> Result<Box<dyn Handle>, String> {
        fs::create_dir_all(resume_dir).map_err(|_| "state-unusable".to_string())?;
        // the storage would seem to be down: every connection to it is refused here
        if link.endpoint.starts_with("https://") {
            if let Some(why) = self.transport.unreadable() {
                eprintln!("[azdrive] {why}");
                return Err("trust-unreadable".to_string());
            }
        }
        let config = S3Config {
            endpoint: link.endpoint.clone(),
            region: link.region.clone(),
            bucket: link.bucket.clone(),
            path_style: link.path_style,
        };
        let drive = S3Drive::new(config, credentials, Box::new(self.transport.clone()))
            .map_err(|_| "link-bad:config".to_string())?;
        Ok(Box::new(S3Handle(drive.with_resume_dir(resume_dir))))
    }
}

/// What went wrong with a drive call, in the terms of a program that goes on or stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The storage does not answer: try later.
    Down,
    /// The storage refuses this computer.
    Denied,
    /// The storage will not take more.
    Full,
    /// This file is the problem.
    File,
}

/// A failure with its code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: Kind,
    pub code: String,
}

/// A drive error as a code and a kind.
#[must_use]
pub fn classify(e: &DriveError) -> Failure {
    let (kind, code) = match e {
        // A file that is still on its way to the drive comes by itself, as a drive that is down does.
        DriveError::Transport(_) | DriveError::NotArrived { .. } => (Kind::Down, "storage-down"),
        DriveError::Denied { .. } | DriveError::Locked { .. } | DriveError::KeyRefused { .. } => {
            (Kind::Denied, "storage-denied")
        }
        DriveError::Service(service) => match service.azlin_error {
            Some(AzlinError::QuotaExceeded) => (Kind::Full, "storage-full"),
            Some(
                AzlinError::ReadOnlyUnpaid
                | AzlinError::ReadOnlyLockdown
                | AzlinError::ReadOnlyOperator
                | AzlinError::ReadOnlyMoving
                | AzlinError::DriveBanned
                | AzlinError::DriveArchived,
            ) => (Kind::Denied, "storage-readonly"),
            Some(AzlinError::CredentialsRevoked) => (Kind::Denied, "storage-denied"),
            Some(AzlinError::SessionExpired | AzlinError::CredentialsStale) => {
                (Kind::Denied, "credentials-expired")
            }
            Some(AzlinError::ClockSkew) => (Kind::Denied, "clock-skew"),
            Some(AzlinError::ObjectTooLarge) => (Kind::File, "file-too-large"),
            Some(
                AzlinError::Unavailable
                | AzlinError::Maintenance
                | AzlinError::Internal
                | AzlinError::MapStale
                | AzlinError::WrongBlock,
            ) => (Kind::Down, "storage-down"),
            _ => match service.status {
                401 | 403 => (Kind::Denied, "storage-denied"),
                404 => (Kind::Denied, "link-bad:bucket"),
                // a storage that does not know `If-None-Match`
                501 => (Kind::Denied, "storage-unsupported"),
                507 => (Kind::Full, "storage-full"),
                408 | 429 | 500..=599 => (Kind::Down, "storage-down"),
                _ => (Kind::File, "upload-failed"),
            },
        },
        DriveError::InvalidConfig(_) => (Kind::Denied, "link-bad:config"),
        DriveError::Io(_) => (Kind::File, "spool-read"),
        DriveError::Protocol(_) => (Kind::Down, "storage-down"),
        DriveError::InvalidKey { .. }
        | DriveError::NotFound { .. }
        | DriveError::InvalidRange { .. }
        | DriveError::Unsupported(_)
        | DriveError::Conflict { .. }
        | DriveError::Corrupt { .. }
        | DriveError::Cancelled => (Kind::File, "upload-failed"),
    };
    Failure {
        kind,
        code: code.to_string(),
    }
}
