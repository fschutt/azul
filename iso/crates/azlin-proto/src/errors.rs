//! Azlin's stable error codes (`x-azlin-error`, D33 / §13.9) and how they map to S3 errors.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AzlinError {
    /// No Raft majority, draining, overloaded: retry on another node.
    Unavailable,
    /// A planned upgrade: retry after `Retry-After`.
    Maintenance,
    QuotaExceeded,
    ReadOnlyUnpaid,
    CredentialsRevoked,
    ObjectTooLarge,
    NameConflict,
    LinkBlocked,
    /// The stored bytes could not be verified (double fault); never wrong bytes.
    Integrity,
    /// Deletes are throttled for this drive (D42), or paused by a lockdown (§18.7).
    DeletePaused,
    /// A bucket on another block: `PermanentRedirect` with the right endpoint.
    WrongBlock,
    Internal,
    /// A banned drive (CONTRACT ban v1): no writes and no presigned links, nothing after its grace.
    DriveBanned,
    /// The session's credentials ran out (or were minted under a signing epoch that ended): the
    /// client refreshes them with its drive token and goes on; nothing for the user to do.
    SessionExpired,
    /// The request was signed with a clock too far from the node's: nothing works until the
    /// device's clock is set.
    ClockSkew,
    /// The client's cluster map is older than the node's (`x-azlin-map` names the node's epoch
    /// and hash): the client fetches it and sends again.
    MapStale,
}

impl AzlinError {
    pub fn as_str(self) -> &'static str {
        match self {
            AzlinError::Unavailable => "unavailable",
            AzlinError::Maintenance => "maintenance",
            AzlinError::QuotaExceeded => "quota_exceeded",
            AzlinError::ReadOnlyUnpaid => "read_only_unpaid",
            AzlinError::CredentialsRevoked => "credentials_revoked",
            AzlinError::ObjectTooLarge => "object_too_large",
            AzlinError::NameConflict => "name_conflict",
            AzlinError::LinkBlocked => "link_blocked",
            AzlinError::Integrity => "integrity",
            AzlinError::DeletePaused => "delete_paused",
            AzlinError::WrongBlock => "wrong_block",
            AzlinError::Internal => "internal",
            AzlinError::DriveBanned => "drive_banned",
            AzlinError::SessionExpired => "session_expired",
            AzlinError::ClockSkew => "clock_skew",
            AzlinError::MapStale => "map_stale",
        }
    }

    pub fn parse(s: &str) -> Option<AzlinError> {
        [
            AzlinError::Unavailable,
            AzlinError::Maintenance,
            AzlinError::QuotaExceeded,
            AzlinError::ReadOnlyUnpaid,
            AzlinError::CredentialsRevoked,
            AzlinError::ObjectTooLarge,
            AzlinError::NameConflict,
            AzlinError::LinkBlocked,
            AzlinError::Integrity,
            AzlinError::DeletePaused,
            AzlinError::WrongBlock,
            AzlinError::Internal,
            AzlinError::DriveBanned,
            AzlinError::SessionExpired,
            AzlinError::ClockSkew,
            AzlinError::MapStale,
        ]
        .into_iter()
        .find(|e| e.as_str() == s)
    }

    /// `(HTTP status, S3 error code)` the error is sent as (§6).
    pub fn s3(self) -> (u16, &'static str) {
        match self {
            AzlinError::Unavailable => (503, "SlowDown"),
            AzlinError::Maintenance => (503, "ServiceUnavailable"),
            AzlinError::QuotaExceeded => (403, "QuotaExceeded"),
            AzlinError::ReadOnlyUnpaid => (403, "AccessDenied"),
            AzlinError::CredentialsRevoked => (403, "InvalidAccessKeyId"),
            AzlinError::ObjectTooLarge => (400, "EntityTooLarge"),
            AzlinError::NameConflict => (412, "PreconditionFailed"),
            AzlinError::LinkBlocked => (403, "AccessDenied"),
            AzlinError::Integrity => (500, "InternalError"),
            AzlinError::DeletePaused => (503, "SlowDown"),
            AzlinError::WrongBlock => (301, "PermanentRedirect"),
            AzlinError::Internal => (500, "InternalError"),
            AzlinError::DriveBanned => (403, "AccessDenied"),
            AzlinError::SessionExpired => (403, "ExpiredToken"),
            AzlinError::ClockSkew => (403, "RequestTimeTooSkewed"),
            AzlinError::MapStale => (409, "AzlinMapStale"),
        }
    }

    /// Seconds for `Retry-After`, when the error is transient.
    pub fn retry_after(self) -> Option<u32> {
        match self {
            AzlinError::Unavailable => Some(0),
            AzlinError::Maintenance => Some(30),
            AzlinError::DeletePaused => Some(5),
            _ => None,
        }
    }

    pub fn is_transient(self) -> bool {
        self.retry_after().is_some()
    }
}

/// `<node>-<sequence>`: the request ID format `ctl trace` understands (§6).
pub fn request_id(node_name: &str, seq: u64) -> String {
    format!("{node_name}-{seq}")
}

pub fn parse_request_id(id: &str) -> Option<(String, u64)> {
    let (node, seq) = id.rsplit_once('-')?;
    Some((node.to_string(), seq.parse().ok()?))
}
