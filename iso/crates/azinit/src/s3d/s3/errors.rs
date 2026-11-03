//! Errors as S3 clients and AzDrive see them: the S3 error code, plus `x-azlin-error`,
//! `Retry-After`, `x-azlin-alt-endpoints` and the request ID, so a client knows whether, when and
//! where to retry.

use azlin_proto::errors::AzlinError;
use http::HeaderMap;
use s3s::{S3Error, S3ErrorCode};

use crate::s3d::NodeError;

/// Adds the azlin headers to `e`. Other endpoints are offered only for a transient error, where
/// another node may succeed.
pub fn with_azlin(mut e: S3Error, code: AzlinError, alt: &[String], request_id: &str) -> S3Error {
    let mut h = e.headers().cloned().unwrap_or_default();
    insert(&mut h, "x-azlin-error", code.as_str());
    if let Some(r) = code.retry_after() {
        insert(&mut h, "retry-after", &r.to_string());
    }
    if !alt.is_empty() && code.is_transient() {
        insert(&mut h, "x-azlin-alt-endpoints", &alt.join(", "));
    }
    insert(&mut h, "x-amz-request-id", request_id);
    e.set_headers(h);
    e.set_request_id(request_id);
    e
}

/// [`azlin`] whose `Retry-After` is `retry` (what is left of a pause), not the code's default.
pub fn azlin_after(
    code: AzlinError,
    msg: impl Into<String>,
    retry: azlin_proto::units::Secs,
    alt: &[String],
    request_id: &str,
) -> S3Error {
    let mut e = azlin(code, msg, alt, request_id);
    let mut h = e.headers().cloned().unwrap_or_default();
    insert(&mut h, "retry-after", &retry.get().to_string());
    e.set_headers(h);
    e
}

/// `e` with `code` in `x-azlin-error` and nothing else added: for a refusal s3s answers before a
/// request has an ID.
pub fn named(mut e: S3Error, code: AzlinError) -> S3Error {
    let mut h = e.headers().cloned().unwrap_or_default();
    insert(&mut h, "x-azlin-error", code.as_str());
    e.set_headers(h);
    e
}

fn insert(h: &mut HeaderMap, name: &'static str, value: &str) {
    if let Ok(v) = http::HeaderValue::from_str(value) {
        h.insert(name, v);
    }
}

/// An S3 error for `code`, with its HTTP status, S3 code and azlin headers.
pub fn azlin(
    code: AzlinError,
    msg: impl Into<String>,
    alt: &[String],
    request_id: &str,
) -> S3Error {
    let (status, s3code) = code.s3();
    let s3code = S3ErrorCode::from_bytes(s3code.as_bytes()).unwrap_or(S3ErrorCode::InternalError);
    let mut e = S3Error::with_message(s3code, msg.into());
    if let Ok(st) = http::StatusCode::from_u16(status) {
        e.set_status_code(st);
    }
    with_azlin(e, code, alt, request_id)
}

/// Maps a node error to the S3 error the client receives.
pub fn from_node(e: NodeError, alt: &[String], request_id: &str) -> S3Error {
    match e {
        // a write that may still apply is told as unavailable: the client tries again, which an
        // idempotent request (or its precondition) makes safe
        NodeError::Unavailable(m) | NodeError::MaybeApplied(m) => {
            azlin(AzlinError::Unavailable, m, alt, request_id)
        }
        NodeError::Integrity => azlin(
            AzlinError::Integrity,
            "stored data could not be verified",
            alt,
            request_id,
        ),
        NodeError::TooLarge => azlin(
            AzlinError::ObjectTooLarge,
            "object too large",
            alt,
            request_id,
        ),
        NodeError::Body(m) => {
            let mut e = S3Error::with_message(S3ErrorCode::IncompleteBody, m);
            e.set_request_id(request_id);
            e
        }
        NodeError::Store(m) => azlin(AzlinError::Internal, format!("store: {m}"), alt, request_id),
        NodeError::Internal(m) => azlin(AzlinError::Internal, m, alt, request_id),
        NodeError::PieceMissing | NodeError::PieceCorrupt => {
            azlin(AzlinError::Integrity, "piece unavailable", alt, request_id)
        }
        NodeError::BodyTimeout => plain(
            S3ErrorCode::RequestTimeout,
            "the request body sent nothing for too long",
            request_id,
        ),
        NodeError::QuotaExceeded => {
            azlin(AzlinError::QuotaExceeded, "drive is full", alt, request_id)
        }
    }
}

/// A plain S3 error with only the request ID header.
pub fn plain(code: S3ErrorCode, msg: impl Into<String>, request_id: &str) -> S3Error {
    let mut e = S3Error::with_message(code, msg.into());
    e.set_request_id(request_id);
    let mut h = HeaderMap::new();
    insert(&mut h, "x-amz-request-id", request_id);
    e.set_headers(h);
    e
}
