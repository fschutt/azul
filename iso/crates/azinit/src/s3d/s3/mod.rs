//! The S3 API (§6) on top of the data path and the Raft metadata. Only what §6 lists; everything else
//! is `NotImplemented` through s3s's defaults.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod auth;
pub mod errors;
pub mod limits;
#[cfg(test)]
mod front_tests;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Instant;

use azlin_proto::errors::AzlinError;
use azlin_proto::raft::{
    ChunkRef, ObjectMeta, RaftRequest, RaftResponse, MAX_OBJECT_SIZE, MAX_PARTS,
};
use azlin_proto::rpc::UploadMeta;
use bytes::Bytes;
use futures::StreamExt;
use s3s::dto::*;
use s3s::{s3_error, S3Error, S3ErrorCode, S3Request, S3Response, S3Result, S3};

use self::auth::{Caller, RequestId};
use crate::s3d::{datapath, Node, NodeError};
use crate::util::now;

pub struct AzlinS3 {
    pub node: Arc<Node>,
}

struct Ctx {
    rid: String,
    caller: Caller,
    started: Instant,
    op: &'static str,
}

/// What HeadBucket tells a client about its drive's quota (D28): the stored bytes the node counts
/// (each object's size as it arrived, after the client's compression and encryption) and the
/// quota they are held against, `x-azlin-used-bytes` / `x-azlin-quota-bytes`.
pub fn usage_headers(used: u64, quota: i64) -> Vec<(&'static str, String)> {
    vec![
        ("x-azlin-used-bytes", used.to_string()),
        ("x-azlin-quota-bytes", quota.max(0).to_string()),
    ]
}

/// What s3s enforces in front of [`AzlinS3`] (body and form caps, signature rules): one place, so the
/// listeners, the front tests and the fuzz target run the same front.
pub fn s3_config() -> s3s::config::S3Config {
    let mut c = s3s::config::S3Config::default();
    // no presigned POST (§6): a signed browser form is refused before access, and an anonymous one -
    // parsed before the access check refuses it - keeps a few small fields and no file
    c.allow_post_signature = false;
    c.post_object_max_file_size = 0;
    c.form_max_field_size = 8 * 1024;
    c.form_max_fields_size = 64 * 1024;
    c.form_max_parts = 16;
    // XML bodies (DeleteObjects, CompleteMultipartUpload) are held whole while s3s parses them: 1,000
    // keys of 1 KiB or 10,000 parts with checksums fit in 4 MiB
    c.xml_max_body_size = 4 << 20;
    // a signed aws-chunked chunk is buffered whole until its signature is checked (SDKs send 64 KiB)
    c.aws_chunked_stream_max_chunk_size = 16 << 20;
    // what s3s's defaults already are, stated so a new s3s cannot loosen them
    c.put_object_max_size = Some(5 << 30);
    c.enable_sig_v2 = false;
    c.presigned_url_max_skew_time_secs = 900;
    c.presigned_url_max_expires_secs = 7 * 86_400;
    c.unsigned_amz_header_allowlist = Vec::new();
    c
}

impl AzlinS3 {
    fn ctx<T>(&self, req: &S3Request<T>, op: &'static str) -> S3Result<Ctx> {
        let rid = req
            .extensions
            .get::<RequestId>()
            .map(|r| r.0.clone())
            .unwrap_or_else(|| self.node.next_request_id());
        let caller = req
            .extensions
            .get::<Caller>()
            .cloned()
            .ok_or_else(|| errors::plain(S3ErrorCode::AccessDenied, "no caller", &rid))?;
        Ok(Ctx {
            rid,
            caller,
            started: Instant::now(),
            op,
        })
    }

    fn done<T>(&self, cx: &Ctx, r: S3Result<S3Response<T>>) -> S3Result<S3Response<T>> {
        let ms = cx.started.elapsed().as_millis() as u64;
        match r {
            Ok(mut resp) => {
                if let Ok(v) = http::HeaderValue::from_str(&cx.rid) {
                    resp.headers.insert("x-amz-request-id", v);
                }
                self.node.stats.record(cx.op, ms, false);
                Ok(resp)
            }
            Err(e) => {
                let is_client = e
                    .status_code()
                    .map(|s| s.is_client_error())
                    .unwrap_or(matches!(
                        e.code(),
                        S3ErrorCode::NoSuchKey
                            | S3ErrorCode::PreconditionFailed
                            | S3ErrorCode::NotModified
                    ));
                self.node.stats.record(cx.op, ms, !is_client);
                if !is_client {
                    log::warn!(target: "azlin::request_error", "{} {} {}: {} ({})", cx.rid, cx.op, cx.caller.bucket, e.code().as_str(), e.message().unwrap_or(""));
                }
                Err(e)
            }
        }
    }

    fn node_err(&self, cx: &Ctx, e: NodeError) -> S3Error {
        errors::from_node(e, &self.node.alt_endpoints(), &cx.rid)
    }

    fn azlin(&self, cx: &Ctx, code: AzlinError, msg: &str) -> S3Error {
        errors::azlin(code, msg, &self.node.alt_endpoints(), &cx.rid)
    }

    async fn propose(&self, cx: &Ctx, req: RaftRequest) -> S3Result<RaftResponse> {
        self.node
            .propose(req)
            .await
            .map_err(|e| self.node_err(cx, e))
    }

    fn body_stream(
        body: Option<StreamingBlob>,
    ) -> impl futures::Stream<Item = Result<Bytes, NodeError>> + Unpin {
        let inner = body
            .map(|b| b.boxed())
            .unwrap_or_else(|| futures::stream::empty().boxed());
        let mapped = inner.map(|r| r.map_err(body_error));
        idle_limited(mapped, std::time::Duration::from_secs(BODY_IDLE_SECS))
    }

    /// Reads and discards up to `cap` bytes of a request body (an early refusal of a PUT).
    async fn drain(body: Option<StreamingBlob>, cap: usize) {
        let mut stream = Self::body_stream(body);
        let mut seen = 0usize;
        while let Some(Ok(chunk)) = stream.next().await {
            seen += chunk.len();
            if seen >= cap {
                break;
            }
        }
    }

    fn quota_precheck(&self, cx: &Ctx, bucket: &str, incoming: u64) -> S3Result<()> {
        let st = self.node.control.get();
        let Some(b) = st.bucket(bucket) else {
            return Ok(());
        };
        if b.quota_bytes <= 0 {
            return Ok(());
        }
        let (used, _) = self.node.usage(bucket);
        if over_quota(used, incoming, b.quota_bytes) {
            return Err(self.azlin(cx, AzlinError::QuotaExceeded, "drive is full"));
        }
        Ok(())
    }

    fn written(&self, cx: &Ctx, r: RaftResponse) -> S3Result<(u64, String, i64, u64)> {
        match r {
            RaftResponse::Written {
                version,
                etag,
                last_modified,
                size,
            } => Ok((version, etag, last_modified, size)),
            RaftResponse::PreconditionFailed => Err(errors::with_azlin(
                s3_error!(PreconditionFailed, "a newer version exists"),
                AzlinError::NameConflict,
                &[],
                &cx.rid,
            )),
            RaftResponse::QuotaExceeded => {
                Err(self.azlin(cx, AzlinError::QuotaExceeded, "drive is full"))
            }
            RaftResponse::NoSuchUpload => Err(errors::plain(
                S3ErrorCode::NoSuchUpload,
                "no such upload",
                &cx.rid,
            )),
            RaftResponse::InvalidPart => Err(errors::plain(
                S3ErrorCode::InvalidPart,
                "one or more parts could not be found or do not match",
                &cx.rid,
            )),
            RaftResponse::EntityTooSmall => Err(errors::plain(
                S3ErrorCode::EntityTooSmall,
                "each part except the last must be at least 5 MiB",
                &cx.rid,
            )),
            RaftResponse::Error(m) => Err(self.azlin(cx, AzlinError::Internal, &m)),
            other => Err(self.azlin(
                cx,
                AzlinError::Internal,
                &format!("unexpected apply result {other:?}"),
            )),
        }
    }

    /// One of the node's body-carrying slots ([`limits::writes`]), waiting up to
    /// [`WRITE_WAIT_SECS`] for one; then `SlowDown`.
    async fn write_slot(&self, cx: &Ctx) -> S3Result<tokio::sync::OwnedSemaphorePermit> {
        let wait = std::time::Duration::from_secs(WRITE_WAIT_SECS);
        match tokio::time::timeout(wait, limits::writes().clone().acquire_owned()).await {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(self.azlin(
                cx,
                AzlinError::Unavailable,
                "too many uploads at once on this node",
            )),
        }
    }

    /// The body's digests against what the client sent ([`digest_mismatch`]); a mismatch aborts
    /// the written chunks (they become garbage, D30).
    async fn check_digests(
        &self,
        cx: &Ctx,
        headers: &http::HeaderMap,
        content_md5: Option<&str>,
        chunks: &[ChunkRef],
        md5: &str,
        sha: &str,
    ) -> S3Result<()> {
        let sha_header = headers
            .get("x-amz-content-sha256")
            .and_then(|v| v.to_str().ok());
        if let Some((code, msg)) = digest_mismatch(sha_header, content_md5, md5, sha) {
            datapath::abort_chunks(&self.node, chunks, Default::default()).await;
            return Err(errors::plain(code, msg, &cx.rid));
        }
        Ok(())
    }

    /// `AccessDenied` unless a listing of `prefix` stays inside the caller's prefix.
    fn prefix_in_scope(&self, cx: &Ctx, prefix: &str) -> S3Result<()> {
        if auth::prefix_in_scope(cx.caller.prefix(), prefix) {
            return Ok(());
        }
        Err(errors::plain(
            S3ErrorCode::AccessDenied,
            auth::OUTSIDE_PREFIX,
            &cx.rid,
        ))
    }

    /// The upload `upload_id` of `bucket` if it was made for `key`, else `NoSuchUpload` (an upload
    /// id names one key, as on AWS).
    async fn upload_of(
        &self,
        cx: &Ctx,
        bucket: &str,
        upload_id: &str,
        key: &str,
    ) -> S3Result<UploadMeta> {
        let up = self
            .node
            .upload_get(bucket, upload_id)
            .await
            .map_err(|e| self.node_err(cx, e))?;
        match up {
            Some(up) if auth::upload_for_key(&up.key, key) => Ok(up),
            _ => Err(errors::plain(
                S3ErrorCode::NoSuchUpload,
                "no such upload",
                &cx.rid,
            )),
        }
    }

    async fn head_meta(&self, cx: &Ctx, bucket: &str, key: &str) -> S3Result<ObjectMeta> {
        let m = self
            .node
            .meta_get(bucket, key, false)
            .await
            .map_err(|e| self.node_err(cx, e))?;
        m.ok_or_else(|| {
            errors::plain(
                S3ErrorCode::NoSuchKey,
                "The specified key does not exist.",
                &cx.rid,
            )
        })
    }
}

fn etag_header(etag: &str) -> ETag {
    ETag::Strong(etag.to_string())
}

fn ts(unix: i64) -> Timestamp {
    Timestamp::from(std::time::UNIX_EPOCH + std::time::Duration::from_secs(unix.max(0) as u64))
}

fn unix_of(t: &Timestamp) -> i64 {
    let odt: time::OffsetDateTime = t.clone().into();
    odt.unix_timestamp()
}

fn cond_matches(cond: &ETagCondition, etag: &str) -> bool {
    match cond.as_etag() {
        None => true, // `*`
        Some(e) => e.value() == etag,
    }
}

/// Evaluates the read preconditions of GET / HEAD (RFC 7232 order as S3 applies it).
fn check_read_conditions(
    rid: &str,
    meta: &ObjectMeta,
    if_match: &Option<IfMatch>,
    if_none_match: &Option<IfNoneMatch>,
    if_modified_since: &Option<IfModifiedSince>,
    if_unmodified_since: &Option<IfUnmodifiedSince>,
) -> S3Result<()> {
    if let Some(c) = if_match {
        if !cond_matches(c, &meta.etag) {
            return Err(errors::plain(
                S3ErrorCode::PreconditionFailed,
                "If-Match failed",
                rid,
            ));
        }
    }
    if let Some(t) = if_unmodified_since {
        if meta.created_at > unix_of(t) && if_match.is_none() {
            return Err(errors::plain(
                S3ErrorCode::PreconditionFailed,
                "If-Unmodified-Since failed",
                rid,
            ));
        }
    }
    if let Some(c) = if_none_match {
        if cond_matches(c, &meta.etag) {
            return Err(errors::plain(S3ErrorCode::NotModified, "", rid));
        }
    }
    if let Some(t) = if_modified_since {
        if meta.created_at <= unix_of(t) && if_none_match.is_none() {
            return Err(errors::plain(S3ErrorCode::NotModified, "", rid));
        }
    }
    Ok(())
}

/// How long a PUT or UploadPart waits for one of the node's write slots before `SlowDown`.
pub const WRITE_WAIT_SECS: u64 = 30;

/// A request body that sends nothing for this long ends its request with `RequestTimeout`.
pub const BODY_IDLE_SECS: u64 = 60;

/// `s`, ended by a [`NodeError::BodyTimeout`] when no item arrives for `idle`.
pub(crate) fn idle_limited<S>(
    s: S,
    idle: std::time::Duration,
) -> futures::stream::BoxStream<'static, Result<Bytes, NodeError>>
where
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin + Send + 'static,
{
    futures::stream::unfold(Some(s), move |state| async move {
        let mut s = state?;
        match tokio::time::timeout(idle, s.next()).await {
            Ok(Some(item)) => Some((item, Some(s))),
            Ok(None) => None,
            // the error ends the stream: nothing more is read from this body
            Err(_) => Some((Err(NodeError::BodyTimeout), None)),
        }
    })
    .boxed()
}

/// What a body's digests answer against what the client sent, if they disagree: `x-amz-content-sha256`
/// (when it is a hash; the signature check streams it too) and `Content-MD5` (base64 of 16 bytes;
/// anything else is AWS's `InvalidDigest`).
pub(crate) fn digest_mismatch(
    content_sha256: Option<&str>,
    content_md5: Option<&str>,
    md5_hex: &str,
    sha_hex: &str,
) -> Option<(S3ErrorCode, &'static str)> {
    if let Some(expected) = content_sha256 {
        if expected.len() == 64 && !expected.eq_ignore_ascii_case(sha_hex) {
            let code = S3ErrorCode::from_bytes(b"XAmzContentSHA256Mismatch")
                .unwrap_or(S3ErrorCode::BadDigest);
            return Some((code, "x-amz-content-sha256 does not match the body"));
        }
    }
    if let Some(expected) = content_md5 {
        let Some(want) = azlin_proto::b64_decode(expected.trim()).filter(|v| v.len() == 16) else {
            return Some((S3ErrorCode::InvalidDigest, "Content-MD5 is not a base64 MD5"));
        };
        if !azlin_proto::hex(&want).eq_ignore_ascii_case(md5_hex) {
            return Some((S3ErrorCode::BadDigest, "Content-MD5 does not match the body"));
        }
    }
    None
}

/// Whether `incoming` more bytes take a drive that stores `used` past its `quota` (0 or less: none).
pub(crate) fn over_quota(used: u64, incoming: u64, quota: i64) -> bool {
    quota > 0 && used.saturating_add(incoming) > quota.unsigned_abs()
}

/// What a request body's read error is to the data path: s3s's size limit is `TooLarge`
/// (`EntityTooLarge`), anything else a broken body.
pub(crate) fn body_error(e: Box<dyn std::error::Error + Send + Sync>) -> NodeError {
    if e.is::<s3s::BodySizeLimitExceeded>() {
        return NodeError::TooLarge;
    }
    NodeError::Body(e.to_string())
}

/// User metadata (`x-amz-meta-*` names and values) a request may set, as on AWS.
pub const MAX_USER_META_BYTES: usize = 2048;

/// Whether user metadata is over [`MAX_USER_META_BYTES`] (names and values, in UTF-8 bytes).
pub(crate) fn meta_too_large(m: &Option<Metadata>) -> bool {
    let Some(m) = m else {
        return false;
    };
    let bytes = m
        .iter()
        .fold(0usize, |sum, (k, v)| sum.saturating_add(k.len()).saturating_add(v.len()));
    bytes > MAX_USER_META_BYTES
}

/// At most this many keys in one DeleteObjects (AWS's limit).
pub const MAX_DELETE_KEYS: usize = 1000;

/// Whether a DeleteObjects of `n` keys is taken (each key is a raft proposal).
pub(crate) fn delete_batch_ok(n: usize) -> bool {
    n <= MAX_DELETE_KEYS
}

/// Whether a CompleteMultipartUpload naming `n` parts is taken (the list is one raft entry, matched
/// part by part in every node's apply).
pub(crate) fn complete_list_ok(n: usize) -> bool {
    n > 0 && n <= MAX_PARTS as usize
}

/// Whether the object `parts` would stitch from upload `up` is over [`MAX_OBJECT_SIZE`] (5 TB): 10,000
/// parts of 5 GiB could make 50 TB. Parts not uploaded count nothing (the state machine refuses
/// them).
pub(crate) fn complete_too_large(up: &UploadMeta, parts: &[(u32, String)]) -> bool {
    let sizes: std::collections::BTreeMap<u32, u64> =
        up.parts.iter().map(|p| (p.number, p.size)).collect();
    let total = parts
        .iter()
        .filter_map(|(n, _)| sizes.get(n))
        .fold(0u64, |sum, size| sum.saturating_add(*size));
    total > MAX_OBJECT_SIZE
}

/// The bytes a GET answers for `range` of an object of `size`: `(start, end exclusive, partial)`, or
/// `None` when the range cannot be satisfied (416).
pub(crate) fn read_range(range: Option<&Range>, size: u64) -> Option<(u64, u64, bool)> {
    match range {
        // an empty answer is no partial content: a range of a 0-byte object is unsatisfiable
        Some(r) => r
            .check(size)
            .ok()
            .filter(|rg| rg.start < rg.end)
            .map(|rg| (rg.start, rg.end, true)),
        None => Some((0, size, false)),
    }
}

/// `Content-Range` of a partial answer `[start, end)` of an object of `size`.
pub(crate) fn content_range(start: u64, end: u64, size: u64) -> String {
    match end.checked_sub(1) {
        Some(last) if start < end => format!("bytes {start}-{last}/{size}"),
        _ => format!("bytes */{size}"),
    }
}

fn meta_error(rid: &str) -> S3Error {
    errors::plain(
        S3ErrorCode::MetadataTooLarge,
        "user metadata is limited to 2 KB",
        rid,
    )
}

fn user_meta(m: &Option<Metadata>) -> Vec<(String, String)> {
    m.as_ref()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

fn meta_map(v: &[(String, String)]) -> Option<Metadata> {
    if v.is_empty() {
        return None;
    }
    Some(v.iter().cloned().collect())
}

fn encode_token(key: &str) -> String {
    azlin_proto::b64url(key.as_bytes())
}

fn decode_token(t: &str) -> Option<String> {
    azlin_proto::b64url_decode(t).and_then(|b| String::from_utf8(b).ok())
}

#[async_trait::async_trait]
impl S3 for AzlinS3 {
    /// No browser form uploads (§6 "presigned POST: no"). s3s's default would run `put_object` for
    /// them, past the write checks of the access hook; `s3_config` already refuses signed forms.
    async fn post_object(
        &self,
        req: S3Request<PostObjectInput>,
    ) -> S3Result<S3Response<PostObjectOutput>> {
        let rid = req
            .extensions
            .get::<RequestId>()
            .map(|r| r.0.clone())
            .unwrap_or_else(|| self.node.next_request_id());
        Err(errors::plain(
            S3ErrorCode::NotImplemented,
            "browser form uploads are not supported",
            &rid,
        ))
    }

    /// Test hooks only (s3-tests, §16.5): a bucket row on this block, then a control refresh.
    async fn create_bucket(
        &self,
        req: S3Request<CreateBucketInput>,
    ) -> S3Result<S3Response<CreateBucketOutput>> {
        let cx = self.ctx(&req, "CreateBucket")?;
        let r = async {
            if !auth::test_hooks() || cx.caller.bucket != "*" {
                return Err(errors::plain(S3ErrorCode::NotImplemented, "buckets come from the token server", &cx.rid));
            }
            let st = self.node.control.get();
            let prefix = st.config("s3tests_bucket_prefix").unwrap_or("s3t-").to_string();
            if !req.input.bucket.starts_with(&prefix) {
                return Err(errors::plain(S3ErrorCode::AccessDenied, "test buckets need the configured prefix", &cx.rid));
            }
            let block = st.block().map(|b| b.id).ok_or_else(|| errors::plain(S3ErrorCode::InternalError, "no block", &cx.rid))?;
            let client = self.node.control.client().ok_or_else(|| errors::plain(S3ErrorCode::InternalError, "no control plane", &cx.rid))?;
            if st.bucket(&req.input.bucket).map(|b| b.deleted_at.is_none()).unwrap_or(false) {
                return Err(errors::plain(S3ErrorCode::BucketAlreadyOwnedByYou, "exists", &cx.rid));
            }
            client
                .execute(
                    "insert or replace into buckets(name, block_id, quota_bytes, read_only, canary, retention_days, created_at, deleted_at) values(?,?,?,0,0,14,?,null)",
                    azlin_proto::args![req.input.bucket.clone(), block, 10_000_000_000i64, crate::util::now()],
                )
                .await
                .map_err(|e| errors::plain(S3ErrorCode::InternalError, e.to_string(), &cx.rid))?;
            self.node.control.refresh_now().await;
            Ok(S3Response::new(CreateBucketOutput {
                location: Some(format!("/{}", req.input.bucket)),
                bucket_arn: None,
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn delete_bucket(
        &self,
        req: S3Request<DeleteBucketInput>,
    ) -> S3Result<S3Response<DeleteBucketOutput>> {
        let cx = self.ctx(&req, "DeleteBucket")?;
        let r = async {
            if !auth::test_hooks() || cx.caller.bucket != "*" {
                return Err(errors::plain(
                    S3ErrorCode::NotImplemented,
                    "buckets come from the token server",
                    &cx.rid,
                ));
            }
            let client = self.node.control.client().ok_or_else(|| {
                errors::plain(S3ErrorCode::InternalError, "no control plane", &cx.rid)
            })?;
            client
                .execute(
                    "update buckets set deleted_at = ? where name = ?",
                    azlin_proto::args![crate::util::now(), req.input.bucket.clone()],
                )
                .await
                .map_err(|e| errors::plain(S3ErrorCode::InternalError, e.to_string(), &cx.rid))?;
            self.node.control.refresh_now().await;
            Ok(S3Response::new(DeleteBucketOutput {}))
        }
        .await;
        self.done(&cx, r)
    }

    async fn put_object(
        &self,
        req: S3Request<PutObjectInput>,
    ) -> S3Result<S3Response<PutObjectOutput>> {
        let cx = self.ctx(&req, "PutObject")?;
        let r = async {
            let input = req.input;
            let declared = input.content_length.unwrap_or(0).max(0) as u64;
            if declared > MAX_OBJECT_SIZE {
                return Err(self.azlin(
                    &cx,
                    AzlinError::ObjectTooLarge,
                    "object too large (max 5 TB)",
                ));
            }
            if meta_too_large(&input.metadata) {
                Self::drain(input.body, 16 << 20).await;
                return Err(meta_error(&cx.rid));
            }
            if let Err(e) = self.quota_precheck(&cx, &input.bucket, declared) {
                // answer after the client has sent (a bounded part of) its body: closing the socket
                // early makes most clients report a connection error instead of the XML
                Self::drain(input.body, 16 << 20).await;
                return Err(e);
            }
            let _write = match self.write_slot(&cx).await {
                Ok(w) => w,
                Err(e) => {
                    Self::drain(input.body, 16 << 20).await;
                    return Err(e);
                }
            };
            let body = Self::body_stream(input.body);
            let (chunks, md5, sha, size) = datapath::write_body(&self.node, body, MAX_OBJECT_SIZE)
                .await
                .map_err(|e| self.node_err(&cx, e))?;
            self.check_digests(
                &cx,
                &req.headers,
                input.content_md5.as_deref(),
                &chunks,
                &md5,
                &sha,
            )
            .await?;
            let meta = ObjectMeta {
                version: 0,
                size,
                etag: md5,
                content_type: input.content_type.map(|c| c.to_string()),
                user_meta: user_meta(&input.metadata),
                created_at: now(),
                chunks: chunks.clone(),
                cache_control: input.cache_control,
                content_disposition: input.content_disposition,
                content_encoding: input.content_encoding,
                deleted_at: None,
            };
            let r = self
                .propose(
                    &cx,
                    RaftRequest::Put {
                        bucket: input.bucket.clone(),
                        key: input.key.clone(),
                        meta,
                        if_match: input.if_match.as_ref().map(|c| {
                            c.as_etag()
                                .map(|e| e.value().to_string())
                                .unwrap_or_else(|| "*".into())
                        }),
                        if_none_match_any: input
                            .if_none_match
                            .as_ref()
                            .map(|c| c.is_any())
                            .unwrap_or(false),
                        quota_bytes: 0,
                    },
                )
                .await;
            let r = match r {
                Ok(r) => r,
                Err(e) => {
                    datapath::abort_chunks(&self.node, &chunks, Default::default()).await;
                    return Err(e);
                }
            };
            if !matches!(r, RaftResponse::Written { .. }) {
                datapath::abort_chunks(&self.node, &chunks, Default::default()).await;
            }
            let (_, etag, _, size) = self.written(&cx, r)?;
            Ok(S3Response::new(PutObjectOutput {
                e_tag: Some(etag_header(&etag)),
                size: Some(size as i64),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn get_object(
        &self,
        req: S3Request<GetObjectInput>,
    ) -> S3Result<S3Response<GetObjectOutput>> {
        let cx = self.ctx(&req, "GetObject")?;
        // the key's request slot stays taken until the body is sent
        let slot = req.extensions.get::<limits::KeySlot>().cloned();
        let r = async {
            let input = req.input;
            let meta = self.head_meta(&cx, &input.bucket, &input.key).await?;
            check_read_conditions(
                &cx.rid,
                &meta,
                &input.if_match,
                &input.if_none_match,
                &input.if_modified_since,
                &input.if_unmodified_since,
            )?;
            let Some((start, end, partial)) = read_range(input.range.as_ref(), meta.size) else {
                let mut e = errors::plain(
                    S3ErrorCode::InvalidRange,
                    "The requested range is not satisfiable",
                    &cx.rid,
                );
                e.set_status_code(http::StatusCode::RANGE_NOT_SATISFIABLE);
                return Err(e);
            };
            let status = partial.then_some(http::StatusCode::PARTIAL_CONTENT);
            let len = end.saturating_sub(start);
            let body = if len == 0 {
                StreamingBlob::from_bytes(Bytes::new())
            } else {
                let rx = datapath::read_stream(self.node.clone(), meta.chunks.clone(), start, end);
                StreamingBlob::wrap(RecvStream(rx, slot))
            };
            let mut out = GetObjectOutput {
                body: Some(body),
                content_length: Some(len as i64),
                e_tag: Some(etag_header(&meta.etag)),
                last_modified: Some(ts(meta.created_at)),
                content_type: meta.content_type.as_deref().and_then(|c| c.parse().ok()),
                metadata: meta_map(&meta.user_meta),
                accept_ranges: Some("bytes".into()),
                cache_control: meta.cache_control.clone(),
                content_disposition: meta.content_disposition.clone(),
                content_encoding: meta.content_encoding.clone(),
                ..Default::default()
            };
            if partial {
                out.content_range = Some(content_range(start, end, meta.size));
            }
            let mut resp = S3Response::new(out);
            resp.status = status;
            Ok(resp)
        }
        .await;
        self.done(&cx, r)
    }

    async fn head_object(
        &self,
        req: S3Request<HeadObjectInput>,
    ) -> S3Result<S3Response<HeadObjectOutput>> {
        let cx = self.ctx(&req, "HeadObject")?;
        let r = async {
            let input = req.input;
            let meta = self.head_meta(&cx, &input.bucket, &input.key).await?;
            check_read_conditions(
                &cx.rid,
                &meta,
                &input.if_match,
                &input.if_none_match,
                &input.if_modified_since,
                &input.if_unmodified_since,
            )?;
            Ok(S3Response::new(HeadObjectOutput {
                content_length: Some(meta.size as i64),
                e_tag: Some(etag_header(&meta.etag)),
                last_modified: Some(ts(meta.created_at)),
                content_type: meta.content_type.as_deref().and_then(|c| c.parse().ok()),
                metadata: meta_map(&meta.user_meta),
                accept_ranges: Some("bytes".into()),
                cache_control: meta.cache_control.clone(),
                content_disposition: meta.content_disposition.clone(),
                content_encoding: meta.content_encoding.clone(),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn delete_object(
        &self,
        req: S3Request<DeleteObjectInput>,
    ) -> S3Result<S3Response<DeleteObjectOutput>> {
        let cx = self.ctx(&req, "DeleteObject")?;
        let r = async {
            let input = req.input;
            let r = self
                .propose(
                    &cx,
                    RaftRequest::Delete {
                        bucket: input.bucket,
                        key: input.key,
                        at: now(),
                        if_match: input.if_match.as_ref().map(|c| {
                            c.as_etag()
                                .map(|e| e.value().to_string())
                                .unwrap_or_else(|| "*".into())
                        }),
                    },
                )
                .await?;
            match r {
                RaftResponse::Deleted { .. } => {
                    let mut resp = S3Response::new(DeleteObjectOutput::default());
                    resp.status = Some(http::StatusCode::NO_CONTENT);
                    Ok(resp)
                }
                RaftResponse::PreconditionFailed => Err(errors::plain(
                    S3ErrorCode::PreconditionFailed,
                    "If-Match failed",
                    &cx.rid,
                )),
                other => Err(self.azlin(&cx, AzlinError::Internal, &format!("{other:?}"))),
            }
        }
        .await;
        self.done(&cx, r)
    }

    async fn delete_objects(
        &self,
        req: S3Request<DeleteObjectsInput>,
    ) -> S3Result<S3Response<DeleteObjectsOutput>> {
        let cx = self.ctx(&req, "DeleteObjects")?;
        let r = async {
            let input = req.input;
            if !delete_batch_ok(input.delete.objects.len()) {
                return Err(errors::plain(
                    S3ErrorCode::MalformedXML,
                    "at most 1000 keys per DeleteObjects",
                    &cx.rid,
                ));
            }
            let quiet = input.delete.quiet.unwrap_or(false);
            let mut deleted = Vec::new();
            let mut errs = Vec::new();
            for o in input.delete.objects {
                if !auth::key_in_scope(cx.caller.prefix(), &o.key) {
                    errs.push(Error {
                        code: Some("AccessDenied".into()),
                        key: Some(o.key),
                        message: Some(auth::OUTSIDE_PREFIX.into()),
                        version_id: None,
                    });
                    continue;
                }
                match self
                    .propose(
                        &cx,
                        RaftRequest::Delete {
                            bucket: input.bucket.clone(),
                            key: o.key.clone(),
                            at: now(),
                            if_match: None,
                        },
                    )
                    .await
                {
                    Ok(RaftResponse::Deleted { .. }) => {
                        if !quiet {
                            deleted.push(DeletedObject {
                                key: Some(o.key),
                                ..Default::default()
                            });
                        }
                    }
                    Ok(other) => errs.push(Error {
                        code: Some("InternalError".into()),
                        key: Some(o.key),
                        message: Some(format!("{other:?}")),
                        version_id: None,
                    }),
                    Err(e) => errs.push(Error {
                        code: Some(e.code().as_str().to_string()),
                        key: Some(o.key),
                        message: e.message().map(String::from),
                        version_id: None,
                    }),
                }
            }
            Ok(S3Response::new(DeleteObjectsOutput {
                deleted: (!deleted.is_empty()).then_some(deleted),
                errors: (!errs.is_empty()).then_some(errs),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn copy_object(
        &self,
        req: S3Request<CopyObjectInput>,
    ) -> S3Result<S3Response<CopyObjectOutput>> {
        let cx = self.ctx(&req, "CopyObject")?;
        let r = async {
            let input = req.input;
            let (src_bucket, src_key) = match &input.copy_source {
                CopySource::Bucket { bucket, key, .. } => (bucket.to_string(), key.to_string()),
                CopySource::AccessPoint { .. } | CopySource::Outpost { .. } => {
                    return Err(errors::plain(
                        S3ErrorCode::InvalidArgument,
                        "access points are not supported",
                        &cx.rid,
                    ))
                }
            };
            if src_bucket != cx.caller.bucket {
                return Err(errors::plain(
                    S3ErrorCode::AccessDenied,
                    "copy source must be in the same bucket",
                    &cx.rid,
                ));
            }
            let st = self.node.control.get();
            match auth::copy_source_refusal(
                cx.caller.prefix(),
                &st.snap.link_blocks,
                &src_bucket,
                &src_key,
            ) {
                None => {}
                Some(auth::SourceRefusal::OutsidePrefix) => {
                    return Err(errors::plain(
                        S3ErrorCode::AccessDenied,
                        auth::OUTSIDE_PREFIX,
                        &cx.rid,
                    ))
                }
                Some(auth::SourceRefusal::LinkBlocked) => {
                    return Err(self.azlin(
                        &cx,
                        AzlinError::LinkBlocked,
                        "the copy source was disabled after a report",
                    ))
                }
            }
            let src = self.head_meta(&cx, &src_bucket, &src_key).await?;
            if let Some(c) = &input.copy_source_if_match {
                if !cond_matches(c, &src.etag) {
                    return Err(errors::plain(
                        S3ErrorCode::PreconditionFailed,
                        "x-amz-copy-source-if-match failed",
                        &cx.rid,
                    ));
                }
            }
            if let Some(c) = &input.copy_source_if_none_match {
                if cond_matches(c, &src.etag) {
                    return Err(errors::plain(
                        S3ErrorCode::PreconditionFailed,
                        "x-amz-copy-source-if-none-match failed",
                        &cx.rid,
                    ));
                }
            }
            if src_key != input.key {
                self.quota_precheck(&cx, &input.bucket, src.size)?;
            }
            let replace = input
                .metadata_directive
                .as_ref()
                .map(|d| d.as_str() == "REPLACE")
                .unwrap_or(false);
            if replace && meta_too_large(&input.metadata) {
                return Err(meta_error(&cx.rid));
            }
            let meta = ObjectMeta {
                version: 0,
                size: src.size,
                etag: src.etag.clone(),
                content_type: if replace {
                    input.content_type.map(|c| c.to_string())
                } else {
                    src.content_type.clone()
                },
                user_meta: if replace {
                    user_meta(&input.metadata)
                } else {
                    src.user_meta.clone()
                },
                created_at: now(),
                chunks: src.chunks.clone(),
                cache_control: if replace {
                    input.cache_control
                } else {
                    src.cache_control.clone()
                },
                content_disposition: if replace {
                    input.content_disposition
                } else {
                    src.content_disposition.clone()
                },
                content_encoding: if replace {
                    input.content_encoding
                } else {
                    src.content_encoding.clone()
                },
                deleted_at: None,
            };
            let r = self
                .propose(
                    &cx,
                    RaftRequest::Put {
                        bucket: input.bucket,
                        key: input.key,
                        meta,
                        if_match: input.if_match.as_ref().map(|c| {
                            c.as_etag()
                                .map(|e| e.value().to_string())
                                .unwrap_or_else(|| "*".into())
                        }),
                        if_none_match_any: input
                            .if_none_match
                            .as_ref()
                            .map(|c| c.is_any())
                            .unwrap_or(false),
                        quota_bytes: 0,
                    },
                )
                .await?;
            let (_, etag, lm, _) = self.written(&cx, r)?;
            Ok(S3Response::new(CopyObjectOutput {
                copy_object_result: Some(CopyObjectResult {
                    e_tag: Some(etag_header(&etag)),
                    last_modified: Some(ts(lm)),
                    ..Default::default()
                }),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn list_objects_v2(
        &self,
        req: S3Request<ListObjectsV2Input>,
    ) -> S3Result<S3Response<ListObjectsV2Output>> {
        let cx = self.ctx(&req, "ListObjectsV2")?;
        let r = async {
            let input = req.input;
            let max_keys = input.max_keys.unwrap_or(1000).clamp(0, 1000);
            let prefix = input.prefix.clone().unwrap_or_default();
            self.prefix_in_scope(&cx, &prefix)?;
            let start_after = match &input.continuation_token {
                Some(t) => Some(decode_token(t).ok_or_else(|| {
                    errors::plain(
                        S3ErrorCode::InvalidArgument,
                        "bad continuation token",
                        &cx.rid,
                    )
                })?),
                None => input.start_after.clone(),
            };
            let page = if max_keys == 0 {
                azlin_proto::raft::ListPage::default()
            } else {
                self.node
                    .meta_list(
                        &input.bucket,
                        &prefix,
                        input.delimiter.as_deref(),
                        start_after.as_deref(),
                        max_keys as u32,
                    )
                    .await
                    .map_err(|e| self.node_err(&cx, e))?
            };
            let url_encode = input
                .encoding_type
                .as_ref()
                .map(|e| e.as_str() == "url")
                .unwrap_or(false);
            let enc = |s: &str| {
                if url_encode {
                    azlin_proto::sigv4::uri_encode(s, false)
                } else {
                    s.to_string()
                }
            };
            let key_count = (page.entries.len() + page.common_prefixes.len()) as i32;
            let contents: Vec<Object> = page
                .entries
                .iter()
                .map(|e| Object {
                    key: Some(enc(&e.key)),
                    size: Some(e.size as i64),
                    e_tag: Some(etag_header(&e.etag)),
                    last_modified: Some(ts(e.last_modified)),
                    storage_class: Some(ObjectStorageClass::from_static(
                        ObjectStorageClass::STANDARD,
                    )),
                    ..Default::default()
                })
                .collect();
            let common: Vec<CommonPrefix> = page
                .common_prefixes
                .iter()
                .map(|p| CommonPrefix {
                    prefix: Some(enc(p)),
                })
                .collect();
            Ok(S3Response::new(ListObjectsV2Output {
                name: Some(input.bucket),
                prefix: Some(enc(&prefix)),
                delimiter: input.delimiter.clone(),
                max_keys: Some(max_keys),
                key_count: Some(key_count),
                is_truncated: Some(page.is_truncated),
                continuation_token: input.continuation_token.clone(),
                next_continuation_token: page.next_token.as_deref().map(encode_token),
                start_after: input.start_after.clone(),
                contents: (!contents.is_empty()).then_some(contents),
                common_prefixes: (!common.is_empty()).then_some(common),
                encoding_type: input.encoding_type,
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    /// ListObjects (v1): what rclone's "Other" provider and older SDKs send. `marker` is `start-after`;
    /// `NextMarker` is the last key of a truncated page (with a delimiter, the last entry or prefix).
    async fn list_objects(
        &self,
        req: S3Request<ListObjectsInput>,
    ) -> S3Result<S3Response<ListObjectsOutput>> {
        let cx = self.ctx(&req, "ListObjects")?;
        let r = async {
            let input = req.input;
            let max_keys = input.max_keys.unwrap_or(1000).clamp(0, 1000);
            let prefix = input.prefix.clone().unwrap_or_default();
            self.prefix_in_scope(&cx, &prefix)?;
            let page = if max_keys == 0 {
                azlin_proto::raft::ListPage::default()
            } else {
                self.node
                    .meta_list(
                        &input.bucket,
                        &prefix,
                        input.delimiter.as_deref(),
                        input.marker.as_deref(),
                        max_keys as u32,
                    )
                    .await
                    .map_err(|e| self.node_err(&cx, e))?
            };
            let url_encode = input
                .encoding_type
                .as_ref()
                .map(|e| e.as_str() == "url")
                .unwrap_or(false);
            let enc = |s: &str| {
                if url_encode {
                    azlin_proto::sigv4::uri_encode(s, false)
                } else {
                    s.to_string()
                }
            };
            let contents: Vec<Object> = page
                .entries
                .iter()
                .map(|e| Object {
                    key: Some(enc(&e.key)),
                    size: Some(e.size as i64),
                    e_tag: Some(etag_header(&e.etag)),
                    last_modified: Some(ts(e.last_modified)),
                    storage_class: Some(ObjectStorageClass::from_static(
                        ObjectStorageClass::STANDARD,
                    )),
                    ..Default::default()
                })
                .collect();
            let common: Vec<CommonPrefix> = page
                .common_prefixes
                .iter()
                .map(|p| CommonPrefix {
                    prefix: Some(enc(p)),
                })
                .collect();
            Ok(S3Response::new(ListObjectsOutput {
                name: Some(input.bucket),
                prefix: Some(enc(&prefix)),
                delimiter: input.delimiter.clone(),
                max_keys: Some(max_keys),
                is_truncated: Some(page.is_truncated),
                marker: Some(input.marker.clone().unwrap_or_default()),
                next_marker: page
                    .is_truncated
                    .then(|| page.next_token.clone().map(|k| enc(&k)))
                    .flatten(),
                contents: (!contents.is_empty()).then_some(contents),
                common_prefixes: (!common.is_empty()).then_some(common),
                encoding_type: input.encoding_type,
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn list_buckets(
        &self,
        req: S3Request<ListBucketsInput>,
    ) -> S3Result<S3Response<ListBucketsOutput>> {
        let cx = self.ctx(&req, "ListBuckets")?;
        let st = self.node.control.get();
        let created = st
            .bucket(&cx.caller.bucket)
            .map(|b| b.created_at)
            .unwrap_or(0);
        let r = Ok(S3Response::new(ListBucketsOutput {
            buckets: Some(vec![Bucket {
                name: Some(cx.caller.bucket.clone()),
                creation_date: Some(ts(created)),
                ..Default::default()
            }]),
            owner: Some(Owner {
                id: Some("azlin".into()),
                display_name: Some("azlin".into()),
            }),
            ..Default::default()
        }));
        self.done(&cx, r)
    }

    async fn head_bucket(
        &self,
        req: S3Request<HeadBucketInput>,
    ) -> S3Result<S3Response<HeadBucketOutput>> {
        let cx = self.ctx(&req, "HeadBucket")?;
        let mut resp = S3Response::new(HeadBucketOutput {
            bucket_region: Some("us-east-1".into()),
            ..Default::default()
        });
        // what the quota counts (D28): the stored bytes that arrived, and the quota
        let bucket = req.input.bucket.to_string();
        let (used, _) = self.node.usage(&bucket);
        let st = self.node.control.get();
        let quota = st.bucket(&bucket).map(|b| b.quota_bytes).unwrap_or(0);
        for (name, value) in usage_headers(used, quota) {
            if let Ok(v) = http::HeaderValue::from_str(&value) {
                resp.headers.insert(name, v);
            }
        }
        self.done(&cx, Ok(resp))
    }

    async fn create_multipart_upload(
        &self,
        req: S3Request<CreateMultipartUploadInput>,
    ) -> S3Result<S3Response<CreateMultipartUploadOutput>> {
        let cx = self.ctx(&req, "CreateMultipartUpload")?;
        let r = async {
            let input = req.input;
            if meta_too_large(&input.metadata) {
                return Err(meta_error(&cx.rid));
            }
            let upload_id = azlin_proto::random_id("u_");
            let r = self
                .propose(
                    &cx,
                    RaftRequest::MultipartCreate {
                        bucket: input.bucket.clone(),
                        key: input.key.clone(),
                        upload_id: upload_id.clone(),
                        content_type: input.content_type.map(|c| c.to_string()),
                        user_meta: user_meta(&input.metadata),
                        at: now(),
                    },
                )
                .await?;
            if !matches!(r, RaftResponse::Ok) {
                return Err(self.azlin(&cx, AzlinError::Internal, &format!("{r:?}")));
            }
            Ok(S3Response::new(CreateMultipartUploadOutput {
                bucket: Some(input.bucket),
                key: Some(input.key),
                upload_id: Some(upload_id),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn upload_part(
        &self,
        req: S3Request<UploadPartInput>,
    ) -> S3Result<S3Response<UploadPartOutput>> {
        let cx = self.ctx(&req, "UploadPart")?;
        let r = async {
            let input = req.input;
            if input.part_number < 1 || input.part_number > MAX_PARTS as i32 {
                return Err(errors::plain(
                    S3ErrorCode::InvalidArgument,
                    "part number must be between 1 and 10000",
                    &cx.rid,
                ));
            }
            let declared = input.content_length.unwrap_or(0).max(0) as u64;
            let early = match self
                .upload_of(&cx, &input.bucket, &input.upload_id, &input.key)
                .await
            {
                Ok(_) => self.quota_precheck(&cx, &input.bucket, declared),
                Err(e) => Err(e),
            };
            let early = match early {
                Ok(()) => self.write_slot(&cx).await.map(Some),
                Err(e) => Err(e),
            };
            let _write = match early {
                Ok(w) => w,
                Err(e) => {
                    // as PutObject: answer after a bounded part of the body, so the client reads
                    // the XML
                    Self::drain(input.body, 16 << 20).await;
                    return Err(e);
                }
            };
            let body = Self::body_stream(input.body);
            let (chunks, md5, sha, size) = datapath::write_body(&self.node, body, MAX_OBJECT_SIZE)
                .await
                .map_err(|e| self.node_err(&cx, e))?;
            self.check_digests(
                &cx,
                &req.headers,
                input.content_md5.as_deref(),
                &chunks,
                &md5,
                &sha,
            )
            .await?;
            let part = azlin_proto::raft::PartMeta {
                number: input.part_number as u32,
                size,
                etag: md5.clone(),
                chunks: chunks.clone(),
                at: now(),
            };
            let r = self
                .propose(
                    &cx,
                    RaftRequest::PartPut {
                        bucket: input.bucket,
                        upload_id: input.upload_id,
                        part,
                    },
                )
                .await;
            let r = match r {
                Ok(r) => r,
                Err(e) => {
                    datapath::abort_chunks(&self.node, &chunks, Default::default()).await;
                    return Err(e);
                }
            };
            if !matches!(r, RaftResponse::Written { .. }) {
                datapath::abort_chunks(&self.node, &chunks, Default::default()).await;
            }
            let (_, etag, _, _) = self.written(&cx, r)?;
            Ok(S3Response::new(UploadPartOutput {
                e_tag: Some(etag_header(&etag)),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn complete_multipart_upload(
        &self,
        req: S3Request<CompleteMultipartUploadInput>,
    ) -> S3Result<S3Response<CompleteMultipartUploadOutput>> {
        let cx = self.ctx(&req, "CompleteMultipartUpload")?;
        let r = async {
            let input = req.input;
            let up = self
                .upload_of(&cx, &input.bucket, &input.upload_id, &input.key)
                .await?;
            let parts: Vec<(u32, String)> = input
                .multipart_upload
                .and_then(|m| m.parts)
                .unwrap_or_default()
                .into_iter()
                .map(|p| {
                    (
                        p.part_number.unwrap_or(0).max(0) as u32,
                        p.e_tag.map(|e| e.value().to_string()).unwrap_or_default(),
                    )
                })
                .collect();
            if parts.is_empty() {
                return Err(errors::plain(
                    S3ErrorCode::InvalidRequest,
                    "no parts given",
                    &cx.rid,
                ));
            }
            if !complete_list_ok(parts.len()) {
                return Err(errors::plain(
                    S3ErrorCode::MalformedXML,
                    "at most 10000 parts per upload",
                    &cx.rid,
                ));
            }
            if complete_too_large(&up, &parts) {
                return Err(self.azlin(
                    &cx,
                    AzlinError::ObjectTooLarge,
                    "object too large (max 5 TB)",
                ));
            }
            let r = self
                .propose(
                    &cx,
                    RaftRequest::MultipartComplete {
                        bucket: input.bucket.clone(),
                        key: input.key.clone(),
                        upload_id: input.upload_id,
                        parts,
                        at: now(),
                        if_match: input.if_match.as_ref().map(|c| {
                            c.as_etag()
                                .map(|e| e.value().to_string())
                                .unwrap_or_else(|| "*".into())
                        }),
                        if_none_match_any: input
                            .if_none_match
                            .as_ref()
                            .map(|c| c.is_any())
                            .unwrap_or(false),
                        quota_bytes: 0,
                    },
                )
                .await?;
            let (_, etag, _, _) = self.written(&cx, r)?;
            let location = format!(
                "{}/{}/{}",
                self.node.public_url(),
                input.bucket,
                azlin_proto::sigv4::uri_encode(&input.key, false)
            );
            Ok(S3Response::new(CompleteMultipartUploadOutput {
                bucket: Some(input.bucket),
                key: Some(input.key),
                e_tag: Some(etag_header(&etag)),
                location: Some(location),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn abort_multipart_upload(
        &self,
        req: S3Request<AbortMultipartUploadInput>,
    ) -> S3Result<S3Response<AbortMultipartUploadOutput>> {
        let cx = self.ctx(&req, "AbortMultipartUpload")?;
        let r = async {
            let input = req.input;
            self.upload_of(&cx, &input.bucket, &input.upload_id, &input.key)
                .await?;
            match self
                .propose(
                    &cx,
                    RaftRequest::MultipartAbort {
                        bucket: input.bucket,
                        upload_id: input.upload_id,
                        at: now(),
                    },
                )
                .await?
            {
                RaftResponse::Ok => {
                    let mut resp = S3Response::new(AbortMultipartUploadOutput::default());
                    resp.status = Some(http::StatusCode::NO_CONTENT);
                    Ok(resp)
                }
                RaftResponse::NoSuchUpload => Err(errors::plain(
                    S3ErrorCode::NoSuchUpload,
                    "no such upload",
                    &cx.rid,
                )),
                other => Err(self.azlin(&cx, AzlinError::Internal, &format!("{other:?}"))),
            }
        }
        .await;
        self.done(&cx, r)
    }

    async fn list_parts(
        &self,
        req: S3Request<ListPartsInput>,
    ) -> S3Result<S3Response<ListPartsOutput>> {
        let cx = self.ctx(&req, "ListParts")?;
        let r = async {
            let input = req.input;
            let up = self
                .upload_of(&cx, &input.bucket, &input.upload_id, &input.key)
                .await?;
            let marker = input.part_number_marker.unwrap_or(0);
            let max = input.max_parts.unwrap_or(1000).clamp(0, 1000) as usize;
            let mut parts: Vec<Part> = up
                .parts
                .iter()
                .filter(|p| p.number as i32 > marker)
                .map(|p| Part {
                    part_number: Some(p.number as i32),
                    size: Some(p.size as i64),
                    e_tag: Some(etag_header(&p.etag)),
                    last_modified: Some(ts(p.at)),
                    ..Default::default()
                })
                .collect();
            let truncated = parts.len() > max;
            parts.truncate(max);
            let next = parts.last().and_then(|p| p.part_number);
            Ok(S3Response::new(ListPartsOutput {
                bucket: Some(input.bucket),
                key: Some(up.key),
                upload_id: Some(input.upload_id),
                is_truncated: Some(truncated),
                max_parts: Some(max as i32),
                part_number_marker: Some(marker),
                next_part_number_marker: if truncated { next } else { None },
                parts: Some(parts),
                storage_class: Some(StorageClass::from_static(StorageClass::STANDARD)),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }

    async fn list_multipart_uploads(
        &self,
        req: S3Request<ListMultipartUploadsInput>,
    ) -> S3Result<S3Response<ListMultipartUploadsOutput>> {
        let cx = self.ctx(&req, "ListMultipartUploads")?;
        let r = async {
            let input = req.input;
            let prefix = input.prefix.clone().unwrap_or_default();
            self.prefix_in_scope(&cx, &prefix)?;
            let max = input.max_uploads.unwrap_or(1000).clamp(0, 1000) as usize;
            let rows = self.node.uploads_list(&input.bucket, &prefix, max + 1);
            let truncated = rows.len() > max;
            let uploads: Vec<MultipartUpload> = rows
                .iter()
                .take(max)
                .map(|(id, key, at)| MultipartUpload {
                    upload_id: Some(id.clone()),
                    key: Some(key.clone()),
                    initiated: Some(ts(*at)),
                    ..Default::default()
                })
                .collect();
            Ok(S3Response::new(ListMultipartUploadsOutput {
                bucket: Some(input.bucket),
                prefix: Some(prefix),
                is_truncated: Some(truncated),
                max_uploads: Some(max as i32),
                uploads: Some(uploads),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }
}

/// An object body: the data path's channel as a `Stream` (`Send + Sync`, as s3s wants).
struct RecvStream(
    tokio::sync::mpsc::Receiver<Result<Bytes, NodeError>>,
    #[allow(dead_code)] Option<limits::KeySlot>,
);

impl futures::Stream for RecvStream {
    type Item = Result<Bytes, NodeError>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}
