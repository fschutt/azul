//! The S3 API on top of the data path and the Raft metadata. Only the operations azlin supports
//! are here; everything else is `NotImplemented` through s3s's defaults.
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
#[cfg(test)]
mod auth_tests;
pub mod errors;
#[cfg(test)]
pub(crate) mod fake_turso_tests;
#[cfg(test)]
mod front_tests;
pub mod limits;
pub mod linger;
pub mod pages;
#[cfg(any(test, feature = "fuzzing"))]
pub mod stub;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Instant;

use azlin_proto::budget::{Budget, Over};
use azlin_proto::errors::AzlinError;
use azlin_proto::keys::HasStoreKeys;
use azlin_proto::outcome::ReadFailed;
use azlin_proto::placement::names::MapHash;
use azlin_proto::raft::{
    ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes, MAX_OBJECT_SIZE, MAX_PARTS,
    MAX_PUT_SIZE,
};
use azlin_proto::rpc::UploadMeta;
use azlin_proto::units::ByteSize;
use bytes::Bytes;
use futures::StreamExt;
use s3s::dto::*;
use s3s::{s3_error, S3Error, S3ErrorCode, S3Request, S3Response, S3Result, S3};

use self::auth::{Caller, RequestId};
use crate::s3d::memory::pressure::{Begin, Body};
use crate::s3d::{datapath, placed, Node, NodeError};
use crate::util::budget::{Clock, Cut, CutFlag, Metered};
use crate::util::now;

/// The S3 operations, as s3s calls them.
pub struct AzlinS3 {
    /// The node they run on.
    pub node: Arc<Node>,
}

/// One request as an operation sees it ([`AzlinS3::ctx`]).
struct Ctx {
    /// The request id, sent back in `x-amz-request-id` and named in errors and logs.
    rid: String,
    /// Who is calling, from the access hook.
    caller: Caller,
    /// When the operation started, for the latency in the request stats.
    started: Instant,
    /// The operation's name, for the request stats and the error log.
    op: &'static str,
    /// Counts the request as being answered while it is.
    _in_flight: crate::s3d::status::InFlight,
}

impl Ctx {
    /// What a body of `bucket` is charged by as it passes ([`limits::metered`]); nothing for the
    /// operator's credential, whose moves and archive runs are not held to a drive's share.
    fn meter(&self, bucket: &str) -> Option<limits::Meter> {
        (!self.caller.operator()).then(|| limits::Meter::new(bucket))
    }
}

/// What HeadBucket tells a client about its drive's quota: the bytes the quota holds (each
/// object's size as it arrived, after the client's compression and encryption, and the parts of
/// unfinished uploads) and the quota, `x-azlin-used-bytes` / `x-azlin-quota-bytes`, with the
/// node's signed statement of the bytes ([`usage_proof`]) when it has one.
pub fn usage_headers(used: u64, quota: i64, proof: Option<String>) -> Vec<(&'static str, String)> {
    let mut headers = vec![
        ("x-azlin-used-bytes", used.to_string()),
        ("x-azlin-quota-bytes", quota.max(0).to_string()),
    ];
    if let Some(proof) = proof {
        headers.push((azlin_proto::usage::USAGE_PROOF_HEADER, proof));
    }
    headers
}

/// Node `node_id`'s statement that `bucket` holds `held` bytes and keeps `retained` bytes of
/// deleted and overwritten versions at `now`, signed with its identity: the app hands it to the
/// token server, which takes a smaller tier only when both fit as the write gate counts them
/// (ARCH27 K1-3).
pub fn usage_proof(
    node_id: i64,
    bucket: &str,
    held: u64,
    retained: u64,
    keys: &impl HasStoreKeys,
    now: i64,
) -> String {
    azlin_proto::usage::UsageProof {
        node_id,
        bucket: bucket.to_string(),
        held,
        retained: Some(retained),
        at: now,
    }
    .header(keys)
}

/// HeadBucket's statement for the drive's owner: `held` and the retained bytes of `bucket` in
/// `db` as the write gate counts them ([`super::meta::db::MetaDb::retained`], what
/// `Node::retained_over` weighs), signed; an error when they do not read, and the caller answers
/// 503 - a statement that under-counts them would let the drive move to a tier its trash and
/// versions do not fit (TESTREVIEW27 mod.rs:3096; K5-1, K1-3).
pub fn owner_usage_proof(
    db: &super::meta::db::MetaDb,
    node_id: i64,
    bucket: &str,
    held: u64,
    keys: &impl HasStoreKeys,
    now: i64,
) -> Result<String, ReadFailed> {
    let retained = db
        .retained(bucket)
        .required("the drive's retained versions")?;
    Ok(usage_proof(node_id, bucket, held, retained, keys, now))
}

/// How far a request's signing time may be from the node's clock, either way (SigV4's 15 minutes).
/// The front judges it on the node's clock ([`skew_refusal`]); s3s judges it again on the system
/// clock, which a dev build widens (`s3d::s3_service`), as a dev clock offset moves the node's
/// clock off the system's.
pub const MAX_SKEW_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::mins(15);

/// What s3s enforces in front of [`AzlinS3`] (body and form caps, signature rules): one place, so the
/// listeners, the front tests and the fuzz target run the same front.
pub fn s3_config() -> s3s::config::S3Config {
    let mut c = s3s::config::S3Config::default();
    // No presigned POST: a signed browser form is refused before access, and an anonymous one
    // (parsed before the access check refuses it) keeps a few small fields and no file.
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
    c.put_object_max_size = Some(azlin_proto::raft::MAX_PUT_SIZE.get());
    c.enable_sig_v2 = false;
    c.presigned_url_max_skew_time_secs = u32::try_from(MAX_SKEW_SECS.get()).unwrap_or(u32::MAX);
    c.presigned_url_max_expires_secs = 7 * 86_400;
    c.unsigned_amz_header_allowlist = Vec::new();
    // a node serves S3 only: s3s also takes a signature scoped to `sts` by default
    c.sig_v4_allowed_services = vec!["s3".to_string()];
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
            _in_flight: crate::s3d::status::InFlight::new(self.node.clone()),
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

    /// A metadata read an answer rests on failed (K5): 503, so the client tries again, maybe at
    /// another node. Never an answer computed from a default (a usage of 0, a drive that fits).
    fn unread(&self, cx: &Ctx, e: ReadFailed) -> S3Error {
        self.node_err(
            cx,
            NodeError::Unavailable(format!("the metadata does not read: {e}")),
        )
    }

    /// A crash test's point on the commit path: the node ends here when a test armed it (with
    /// hooks on and nothing armed, one atomic load). Where the crash only returns an error (unit
    /// tests), a body not yet committed is given up as an abort would.
    async fn crash_point(
        &self,
        cx: &Ctx,
        point: &str,
        uncommitted: Option<&placed::BodyWritten>,
    ) -> S3Result<()> {
        let Err(e) = self.node.store.faults.crash_point(point) else {
            return Ok(());
        };
        if let Some(w) = uncommitted {
            w.abort(&self.node).await;
        }
        Err(self.node_err(cx, NodeError::Internal(e.to_string())))
    }

    fn azlin(&self, cx: &Ctx, code: AzlinError, msg: &str) -> S3Error {
        errors::azlin(code, msg, &self.node.alt_endpoints(), &cx.rid)
    }

    /// What a write the gate let through only as the owner's index commit ([`auth::IndexCommit`])
    /// is told when it does not fit: the drive state's own refusal.
    fn held(&self, cx: &Ctx, held: &auth::IndexCommit) -> S3Error {
        errors::azlin(held.code, held.why, &self.node.alt_endpoints(), &cx.rid)
    }

    /// The quota an owner's index commit of `new_len` bytes at `key` carries, when the gate let
    /// it through only as one ([`auth::IndexCommit`]): refused as the gate would have unless it
    /// fits the drive's line ([`auth::index_put_fits`]), which its Raft entry holds it to again.
    /// `Ok(None)` for any other write.
    async fn index_quota(
        &self,
        cx: &Ctx,
        held: Option<&auth::IndexCommit>,
        bucket: &str,
        key: &str,
        new_len: u64,
    ) -> S3Result<Option<QuotaCheck>> {
        let Some(held) = held else {
            return Ok(None);
        };
        // as the state machine counts the owner's bytes for the quota; unread: 503, nothing is
        // decided from a default
        let (b, k) = (bucket.to_string(), key.to_string());
        let (stored_now, replaced) = self
            .node
            .sm
            .read(move |db| {
                let stored = db.held(&b).required("the drive's stored bytes")?;
                let replaced = db
                    .charged_size(&b, &k, None)
                    .required("the size an overwrite frees")?;
                Ok((stored, replaced))
            })
            .await
            .map_err(|e| self.unread(cx, e))?;
        let fits = auth::index_put_fits(
            held.access,
            held.credential,
            key,
            stored_now,
            Some(held.frozen_at),
            replaced,
            new_len,
        );
        if !fits {
            return Err(self.held(cx, held));
        }
        Ok(Some(held.quota(self.quota_of(bucket))))
    }

    async fn propose(&self, cx: &Ctx, req: RaftRequest) -> S3Result<RaftResponse> {
        self.node
            .propose(charged(cx.caller.share(), req))
            .await
            .map_err(|e| self.node_err(cx, e))
    }

    /// A request body as the node's errors: what it ends with ([`body_error`]). Its time and rate
    /// are judged where it enters the front ([`guard_body`], [`limits::S3_BODY`]), not here, so that
    /// the XML bodies s3s reads whole have them too. Ended stays ended: a write that fails after the
    /// whole body was read drains it again.
    fn body_stream(
        body: Option<StreamingBlob>,
    ) -> impl futures::Stream<Item = Result<Bytes, NodeError>> + Unpin {
        let inner = body
            .map(|b| b.boxed())
            .unwrap_or_else(|| futures::stream::empty().boxed());
        inner.map(|r| r.map_err(body_error)).fuse()
    }

    /// Reads and discards up to `cap` bytes of a request body (an early refusal of a PUT).
    async fn drain(body: Option<StreamingBlob>, cap: usize) {
        Self::drain_rest(&mut Self::body_stream(body), cap).await
    }

    /// Reads and discards up to `cap` more bytes of a body a refused write stopped reading (the
    /// state machine's quota refusing the upload session, say): answered with the rest unread,
    /// the client meets a closed connection instead of the XML.
    async fn drain_rest<S>(stream: &mut S, cap: usize)
    where
        S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
    {
        let mut seen = 0usize;
        while let Some(Ok(chunk)) = stream.next().await {
            seen += chunk.len();
            if seen >= cap {
                break;
            }
        }
    }

    /// The early answer, before the body is read: `incoming` more bytes against what the bucket
    /// holds for its owner (the owner's stored bytes and parts of unfinished uploads), net of the
    /// object it replaces (`replaces`: its key), so a full drive still rewrites an object of the
    /// same size. A share's write is held against the share's cap and the share's bytes instead
    /// (S14); the owner's quota never counts it. The state machine checks again when the write
    /// applies, with the leader's quota and in log order.
    async fn quota_precheck(
        &self,
        cx: &Ctx,
        bucket: &str,
        replaces: Option<&str>,
        incoming: u64,
    ) -> S3Result<()> {
        let share = cx.caller.share();
        // every read below that fails answers 503: the early answer is never made from a 0
        let freed = match replaces {
            Some(key) => self
                .node
                .charged_size(bucket, key, share)
                .await
                .map_err(|e| self.unread(cx, e))?,
            None => 0,
        };
        if let Some(share) = share {
            let st = self.node.control.get();
            let cap = st
                .share_grant(share)
                .filter(|g| g.writable())
                .map_or(0, |g| g.cap_bytes.get());
            let held = self
                .node
                .share_held(bucket, share)
                .await
                .map_err(|e| self.unread(cx, e))?;
            if QuotaCheck::Enforce(StoredBytes(cap)).refuses(held, incoming, freed) {
                return Err(self.azlin(cx, AzlinError::QuotaExceeded, "the share is full"));
            }
            return Ok(());
        }
        // trash and versions past 1x the quota count too (OD28)
        let held = self
            .node
            .quota_count(bucket)
            .await
            .map_err(|e| self.unread(cx, e))?;
        if self.quota_of(bucket).refuses(held, incoming, freed) {
            return Err(self.azlin(cx, AzlinError::QuotaExceeded, "drive is full"));
        }
        Ok(())
    }

    /// The quota check a write to `bucket` is proposed with, from this node's control state; the
    /// leader stamps its own before the entry is logged.
    fn quota_of(&self, bucket: &str) -> QuotaCheck {
        let st = self.node.control.get();
        QuotaCheck::of_quota(st.bucket(bucket).map(|b| b.quota_bytes))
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

    /// One of the node's body-carrying slots for `bucket` ([`limits::writes`]: the bucket's
    /// share, then the node's), waiting up to [`WRITE_WAIT_SECS`] for one; then `SlowDown`.
    async fn write_slot(&self, cx: &Ctx, bucket: &str, body: Body) -> S3Result<limits::WriteSlot> {
        let wait = WRITE_WAIT_SECS.to_duration();
        match tokio::time::timeout(wait, limits::writes().acquire(bucket)).await {
            Ok(Some(slot)) => self.may_begin(cx, body).map(|()| slot),
            _ => Err(self.azlin(
                cx,
                AzlinError::Unavailable,
                "too many uploads at once on this node",
            )),
        }
    }

    /// One of the node's GET streams ([`limits::reads`], REVIEW27 R24) for `bucket`, out of its
    /// share of them (REVIEW28 B6-1), waiting up to [`READ_WAIT_SECS`] for one; then `SlowDown`.
    /// The operator's moves and archive runs are not held to a drive's share, as everywhere else
    /// in the front.
    async fn read_slot(&self, cx: &Ctx, bucket: &str, body: Body) -> S3Result<limits::WriteSlot> {
        let wait = READ_WAIT_SECS.to_duration();
        let share = limits::read_share(cx.caller.operator(), bucket);
        match limits::read_slot(limits::reads(), share, wait).await {
            Some(slot) => self.may_begin(cx, body).map(|()| slot),
            None => Err(self.azlin(
                cx,
                AzlinError::Unavailable,
                "too many downloads at once on this node",
            )),
        }
    }

    /// `SlowDown` for a large body while the node cannot read how much memory it has: another node takes it.
    fn may_begin(&self, cx: &Ctx, body: Body) -> S3Result<()> {
        match self.node.pressure.begin(body) {
            Begin::Yes => Ok(()),
            Begin::NotNow => Err(self.azlin(
                cx,
                AzlinError::Unavailable,
                "this node begins no large transfers now",
            )),
        }
    }

    /// The body's digests against what the client sent ([`digest_mismatch`]); a mismatch aborts
    /// the written body (its chunks become garbage).
    async fn check_digests(
        &self,
        cx: &Ctx,
        headers: &http::HeaderMap,
        content_md5: Option<&str>,
        written: &placed::BodyWritten,
    ) -> S3Result<()> {
        let sha_header = headers
            .get("x-amz-content-sha256")
            .and_then(|v| v.to_str().ok());
        if let Some((code, msg)) =
            digest_mismatch(sha_header, content_md5, &written.md5, &written.sha256)
        {
            written.abort(&self.node).await;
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

    /// The object at `key` when it is byte for byte what a key that only adds sent (`size` where it
    /// is known, and the ETag of its bytes): its answer was lost and it sent the object again. Such a
    /// key may not look for itself, and "there is one already" would read as a failed backup. Nothing
    /// is changed, and nothing is told but what the caller proved to have: the whole content.
    async fn added_before(
        &self,
        cx: &Ctx,
        bucket: &str,
        key: &str,
        size: Option<azlin_proto::units::ByteSize>,
        etag: &str,
    ) -> S3Result<Option<ObjectMeta>> {
        if !cx.caller.perms.only_adds() {
            return Ok(None);
        }
        let there = self
            .node
            .meta_get(bucket, key, false)
            .await
            .map_err(|e| self.node_err(cx, e))?;
        Ok(there.filter(|m| m.etag == etag && size.is_none_or(|n| m.size.get() == n.get())))
    }

    /// The upload `upload_id` of `bucket` if it was made for `key`, else `NoSuchUpload` (an upload
    /// id names one key, as on AWS). For a key that only adds, one it started itself
    /// ([`Caller::owns_upload`]).
    async fn upload_of(
        &self,
        cx: &Ctx,
        bucket: &str,
        upload_id: &str,
        key: &str,
    ) -> S3Result<UploadMeta> {
        if !cx.caller.owns_upload(upload_id) {
            return Err(errors::plain(
                S3ErrorCode::NoSuchUpload,
                "no such upload",
                &cx.rid,
            ));
        }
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

/// A conditional write's `If-Match` as the state machine takes it: the ETag, or `*`.
fn if_match_value(cond: Option<&ETagCondition>) -> Option<String> {
    cond.map(|c| {
        c.as_etag()
            .map(|e| e.value().to_string())
            .unwrap_or_else(|| "*".into())
    })
}

/// Whether a conditional write says `If-None-Match: *`.
fn none_match_any(cond: Option<&ETagCondition>) -> bool {
    cond.is_some_and(|c| c.is_any())
}

/// Whether a write goes in only while nothing is at its key: when the request says so, and for a
/// key that only adds whatever the request says. The state machine asks it in the entry that
/// writes, so two writes at once are one new object and one refusal.
fn must_be_new(caller: &Caller, cond: Option<&ETagCondition>) -> bool {
    caller.perms.only_adds() || none_match_any(cond)
}

/// Whether a listing asked for `encoding-type=url`.
fn wants_url_encoding(t: &Option<EncodingType>) -> bool {
    t.as_ref().is_some_and(|e| e.as_str() == "url")
}

/// A key or prefix in a listing, URL-encoded when the client asked for it.
fn list_key(s: &str, url_encode: bool) -> String {
    if url_encode {
        azlin_proto::sigv4::uri_encode(s, false)
    } else {
        s.to_string()
    }
}

/// A listing page's `Contents` and `CommonPrefixes` (ListObjects and ListObjectsV2 alike).
fn list_body(
    page: &azlin_proto::raft::ListPage,
    url_encode: bool,
) -> (Vec<Object>, Vec<CommonPrefix>) {
    let contents = page
        .entries
        .iter()
        .map(|e| Object {
            key: Some(list_key(&e.key, url_encode)),
            size: Some(e.size.to_i64()),
            e_tag: Some(etag_header(&e.etag)),
            last_modified: Some(ts(e.last_modified)),
            storage_class: Some(ObjectStorageClass::from_static(
                ObjectStorageClass::STANDARD,
            )),
            ..Default::default()
        })
        .collect();
    let common = page
        .common_prefixes
        .iter()
        .map(|p| CommonPrefix {
            prefix: Some(list_key(p, url_encode)),
        })
        .collect();
    (contents, common)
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
pub const WRITE_WAIT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30);

/// How long a GET waits for one of the node's read streams ([`limits::reads`]) before `SlowDown`.
pub const READ_WAIT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(10);

/// A request body that sends nothing for this long ends its request with `RequestTimeout`.
pub const BODY_IDLE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);

/// What a body's digests answer against what the client sent, if they disagree: `x-amz-content-sha256`
/// (when it is a hash; the signature check streams it too) and `Content-MD5` (base64 of 16 bytes;
/// anything else is AWS's `InvalidDigest`).
pub fn digest_mismatch(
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
            return Some((
                S3ErrorCode::InvalidDigest,
                "Content-MD5 is not a base64 MD5",
            ));
        };
        if !azlin_proto::hex(&want).eq_ignore_ascii_case(md5_hex) {
            return Some((
                S3ErrorCode::BadDigest,
                "Content-MD5 does not match the body",
            ));
        }
    }
    None
}

/// A write through a share's credential, charged to the share (S14): its Put, Commit,
/// CompleteMultipartUpload, upload session or multipart part goes in a `Charged` entry, whose
/// cap the leader fills from the grant. Everything else is proposed as it is.
pub fn charged(share: Option<&str>, req: RaftRequest) -> RaftRequest {
    match (share, &req) {
        (
            Some(s),
            RaftRequest::Put { .. }
            | RaftRequest::Commit { .. }
            | RaftRequest::MultipartComplete { .. }
            | RaftRequest::SessionOpen { .. }
            | RaftRequest::PartPut { .. }
            | RaftRequest::PartCommit { .. },
        ) => RaftRequest::Charged {
            share: s.to_string(),
            cap_bytes: 0,
            inner: Box::new(req),
        },
        _ => req,
    }
}

/// What a request body's read error is to the data path: s3s's size limit is `TooLarge`
/// (`EntityTooLarge`), a body the front cut for going over its budget (`guard_body`) is what the
/// cut says (`cut_error`), anything else a broken body. The cause is looked for down the chain
/// of sources: s3s wraps the error of the body under an aws-chunked stream's own.
pub fn body_error(e: Box<dyn std::error::Error + Send + Sync>) -> NodeError {
    let mut link: Option<&(dyn std::error::Error + 'static)> = Some(e.as_ref());
    while let Some(err) = link {
        if err.is::<s3s::BodySizeLimitExceeded>() {
            return NodeError::TooLarge;
        }
        if let Some(cut) = err.downcast_ref::<Cut>() {
            return cut_error(cut);
        }
        link = err.source();
    }
    NodeError::Body(e.to_string())
}

/// What a body cut by the front is to the data path: silence is [`NodeError::BodyTimeout`], a rate
/// under the floor [`NodeError::BodyTooSlow`] (it is not told it sent nothing), more than the body
/// may carry `TooLarge`.
fn cut_error(cut: &Cut) -> NodeError {
    match cut {
        Cut::Over(Over::Idle) => NodeError::BodyTimeout,
        Cut::Over(Over::TooSlow) => NodeError::BodyTooSlow,
        Cut::Over(Over::TooBig) => NodeError::TooLarge,
        Cut::Over(Over::Total) => NodeError::Body(errors::cut_words(Over::Total).1),
        Cut::Body(e) => NodeError::Body(e.to_string()),
    }
}

/// User metadata (`x-amz-meta-*` names and values) a request may set, as on AWS.
pub const MAX_USER_META_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(2048);

/// Whether user metadata is over [`MAX_USER_META_BYTES`] (names and values, in UTF-8 bytes).
pub fn meta_too_large(m: &Option<Metadata>) -> bool {
    let Some(m) = m else {
        return false;
    };
    let bytes = m.iter().fold(0usize, |sum, (k, v)| {
        sum.saturating_add(k.len()).saturating_add(v.len())
    });
    bytes > MAX_USER_META_BYTES.to_usize()
}

/// At most this many keys in one DeleteObjects (AWS's limit).
pub const MAX_DELETE_KEYS: usize = 1000;

/// Whether a DeleteObjects of `n` keys is taken (each key is a raft proposal).
pub fn delete_batch_ok(n: usize) -> bool {
    n <= MAX_DELETE_KEYS
}

/// Whether a CompleteMultipartUpload naming `n` parts is taken (the list is one raft entry, matched
/// part by part in every node's apply).
pub fn complete_list_ok(n: usize) -> bool {
    n > 0 && n <= MAX_PARTS as usize
}

/// Whether a PutObject or an UploadPart that declares `declared` bytes is over [`MAX_PUT_SIZE`]
/// (5 GiB, as on S3): refused at its head, before a byte of its body is stored.
pub fn too_large_for_one_put(declared: u64) -> bool {
    declared > MAX_PUT_SIZE.get()
}

/// How long a PUT says its body is. One without a `Content-Length` may grow to 5 GiB.
fn said(content_length: Option<u64>) -> Body {
    match content_length {
        Some(length) => Body::Of(ByteSize::new(length)),
        None => Body::NotSaid,
    }
}

/// Whether the object `parts` would stitch from upload `up` is over [`MAX_OBJECT_SIZE`] (5 TB): 10,000
/// parts of 5 GiB could make 50 TB. Parts not uploaded count nothing (the state machine refuses
/// them).
pub fn complete_too_large(up: &UploadMeta, parts: &[(u32, String)]) -> bool {
    complete_size(up, parts) > MAX_OBJECT_SIZE.get()
}

/// The bytes of the object a completion of `up` with `parts` makes: its named parts' sizes.
pub fn complete_size(up: &UploadMeta, parts: &[(u32, String)]) -> u64 {
    let sizes: std::collections::BTreeMap<u32, u64> =
        up.parts.iter().map(|p| (p.number, p.size.get())).collect();
    parts
        .iter()
        .filter_map(|(n, _)| sizes.get(n))
        .fold(0u64, |sum, size| sum.saturating_add(*size))
}

/// The bytes a GET answers for `range` of an object of `size`: `(start, end exclusive, partial)`, or
/// `None` when the range cannot be satisfied (416).
pub fn read_range(range: Option<&Range>, size: u64) -> Option<(u64, u64, bool)> {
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
pub fn content_range(start: u64, end: u64, size: u64) -> String {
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

/// The user metadata a write by `operator` (or not) stores: the service's own
/// (`x-amz-meta-azlin-...`, the contract's [`azlin_proto::raft::is_service_metadata`]: a bucket
/// move's mark [`azlin_proto::raft::MOVED_HEADER`] among them) only from the operator's
/// credential, so no client's write, copy or upload is ever taken for a mover's copy (OD21).
fn own_meta(meta: Vec<(String, String)>, operator: bool) -> Vec<(String, String)> {
    if operator {
        return meta;
    }
    meta.into_iter()
        .filter(|(k, _)| !azlin_proto::raft::is_service_metadata(&format!("x-amz-meta-{k}")))
        .collect()
}

/// Why a request with `x-azlin-if-moved` from anyone but the operator's credential is refused.
const MOVED_ONLY_REFUSED: &str =
    "x-azlin-if-moved is a bucket move's, the operator's credential alone sends it";

/// The entry a write proposes: as it is, or, for a request with `x-azlin-if-moved`
/// (`moved_only`), a bucket move's late write ([`RaftRequest::PutIfMoved`], OD21) that
/// replaces the key only while its current version is the mover's copy. Only the operator's
/// credential sends that header; anyone else is refused with [`MOVED_ONLY_REFUSED`].
fn moved_write(
    req: RaftRequest,
    moved_only: bool,
    operator: bool,
) -> Result<RaftRequest, &'static str> {
    match (moved_only, operator) {
        (false, _) => Ok(req),
        (true, true) => Ok(RaftRequest::PutIfMoved {
            inner: Box::new(req),
        }),
        (true, false) => Err(MOVED_ONLY_REFUSED),
    }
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
    /// No browser form uploads (no presigned POST). s3s's default would run `put_object` for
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

    /// Test hooks only (s3-tests): a bucket row on this block, then a control refresh.
    async fn create_bucket(
        &self,
        req: S3Request<CreateBucketInput>,
    ) -> S3Result<S3Response<CreateBucketOutput>> {
        let cx = self.ctx(&req, "CreateBucket")?;
        let r = async {
            if !self.node.control.test_hooks() || cx.caller.bucket != "*" {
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
            if !self.node.control.test_hooks() || cx.caller.bucket != "*" {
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
        let moved_only = req.headers.contains_key(azlin_proto::raft::IF_MOVED_HEADER);
        let held = req.extensions.get::<auth::IndexCommit>().copied();
        let r = async {
            let input = req.input;
            if moved_only && !cx.caller.operator() {
                Self::drain(input.body, 16 << 20).await;
                return Err(errors::plain(
                    S3ErrorCode::AccessDenied,
                    MOVED_ONLY_REFUSED,
                    &cx.rid,
                ));
            }
            // None: no Content-Length, a body of unknown length, for which the session holds all
            // the body may grow to (X-DELTA-EDGE-7); the early checks below see 0 as before
            let sent_length = input.content_length.map(|n| n.max(0) as u64);
            let declared = sent_length.unwrap_or(0);
            if too_large_for_one_put(declared) {
                return Err(self.azlin(
                    &cx,
                    AzlinError::ObjectTooLarge,
                    "object too large for one PUT (max 5 GiB; a bigger object goes up as a multipart upload)",
                ));
            }
            if meta_too_large(&input.metadata) {
                Self::drain(input.body, 16 << 20).await;
                return Err(meta_error(&cx.rid));
            }
            // an owner's index commit on a drive that takes no writes: within the drive's line
            // (its object's size checked again once the body is in)
            let index_quota =
                match self
                    .index_quota(&cx, held.as_ref(), &input.bucket, &input.key, declared)
                    .await
                {
                    Ok(q) => q,
                    Err(e) => {
                        Self::drain(input.body, 16 << 20).await;
                        return Err(e);
                    }
                };
            if let Err(e) = self
                .quota_precheck(&cx, &input.bucket, Some(&input.key), declared)
                .await
            {
                // answer after the client has sent (a bounded part of) its body: closing the socket
                // early makes most clients report a connection error instead of the XML
                Self::drain(input.body, 16 << 20).await;
                return Err(e);
            }
            let _write = match self
                .write_slot(&cx, &input.bucket, said(sent_length))
                .await
            {
                Ok(w) => w,
                Err(e) => {
                    Self::drain(input.body, 16 << 20).await;
                    return Err(e);
                }
            };
            // charged to the bucket's bytes as it comes in
            let mut body = limits::metered(Self::body_stream(input.body), cx.meter(&input.bucket));
            let quota = index_quota.unwrap_or_else(|| self.quota_of(&input.bucket));
            let written = match placed::write_body(
                &self.node,
                &input.bucket,
                Some(&input.key),
                sent_length,
                quota,
                &mut body,
                MAX_PUT_SIZE,
                cx.caller.share(),
            )
            .await
            {
                Ok(w) => w,
                Err(e) => {
                    Self::drain_rest(&mut body, 16 << 20).await;
                    return Err(self.node_err(&cx, e));
                }
            };
            self.check_digests(&cx, &req.headers, input.content_md5.as_deref(), &written)
                .await?;
            if let Some(held) = &held {
                if written.size.get() > auth::INDEX_OBJECT_MAX {
                    written.abort(&self.node).await;
                    return Err(self.held(&cx, held));
                }
            }
            let meta = ObjectMeta {
                version: 0,
                size: written.size,
                etag: written.md5.clone(),
                content_type: input.content_type.map(|c| c.to_string()),
                user_meta: own_meta(user_meta(&input.metadata), cx.caller.operator()),
                created_at: now(),
                chunks: written.chunks.clone(),
                cache_control: input.cache_control,
                content_disposition: input.content_disposition,
                content_encoding: input.content_encoding,
                deleted_at: None,
            };
            let commit = written.put_request(
                input.bucket.clone(),
                input.key.clone(),
                meta,
                if_match_value(input.if_match.as_ref()),
                must_be_new(&cx.caller, input.if_none_match.as_ref()),
            );
            // a bucket move's late write replaces only the mover's copy (OD21)
            let commit = match moved_write(commit, moved_only, cx.caller.operator()) {
                Ok(c) => c,
                Err(why) => {
                    written.abort(&self.node).await;
                    return Err(errors::plain(S3ErrorCode::AccessDenied, why, &cx.rid));
                }
            };
            self.crash_point(&cx, "before_commit", Some(&written))
                .await?;
            let r = match self.propose(&cx, commit).await {
                Ok(r) => r,
                Err(e) => {
                    written.abort(&self.node).await;
                    return Err(e);
                }
            };
            self.crash_point(&cx, "after_commit", None).await?;
            // a placed commit that was not written ended its session already; a block write's
            // pieces become garbage here
            if !matches!(r, RaftResponse::Written { .. }) && written.session.is_none() {
                written.abort(&self.node).await;
            }
            if matches!(r, RaftResponse::PreconditionFailed) {
                let size = Some(written.size);
                if let Some(m) = self
                    .added_before(&cx, &input.bucket, &input.key, size, &written.md5)
                    .await?
                {
                    return Ok(S3Response::new(PutObjectOutput {
                        e_tag: Some(etag_header(&m.etag)),
                        size: Some(m.size.to_i64()),
                        ..Default::default()
                    }));
                }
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
            let Some((start, end, partial)) = read_range(input.range.as_ref(), meta.size.get())
            else {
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
                // a client's read: what it misses is admitted to the object cache under its name;
                // the storage canary's bucket proves the disks, so its reads neither hit nor admit
                let reader = if crate::s3d::canary::is_canary_bucket(&input.bucket) {
                    crate::s3d::memory::cache::Reader::Verify
                } else {
                    crate::s3d::memory::cache::Reader::Client {
                        bucket: input.bucket.clone(),
                        key: input.key.clone(),
                    }
                };
                // one of the node's read streams, held until the body is sent or cut off (R24)
                let size = Body::Of(ByteSize::new(len));
                let read = self.read_slot(&cx, &input.bucket, size).await?;
                let mut rx = datapath::read_stream(
                    self.node.clone(),
                    meta.chunks.clone(),
                    start,
                    end,
                    reader,
                );
                // the first piece is read before the headers go out: an object whose start
                // cannot be read is answered with an error status, never a 200 that breaks off
                // (a later chunk that fails can only break the body off)
                let first = match rx.recv().await {
                    Some(Ok(b)) => Some(b),
                    Some(Err(e)) => return Err(self.node_err(&cx, e)),
                    None => None,
                };
                // charged to the bucket's bytes as it goes out
                StreamingBlob::wrap(limits::metered(
                    RecvStream::new(first, rx, slot, read, limits::reads()),
                    cx.meter(&input.bucket),
                ))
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
                out.content_range = Some(content_range(start, end, meta.size.get()));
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
                content_length: Some(meta.size.to_i64()),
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
        // a bucket move's sweep deletes only the mover's copy (OD21): the operator's alone
        let moved_only = req.headers.contains_key(azlin_proto::raft::IF_MOVED_HEADER);
        let r = async {
            if moved_only && !cx.caller.operator() {
                return Err(errors::plain(
                    S3ErrorCode::AccessDenied,
                    MOVED_ONLY_REFUSED,
                    &cx.rid,
                ));
            }
            let input = req.input;
            let request = if moved_only {
                RaftRequest::DeleteMoved {
                    bucket: input.bucket,
                    key: input.key,
                    at: now(),
                }
            } else {
                RaftRequest::Delete {
                    bucket: input.bucket,
                    key: input.key,
                    at: now(),
                    if_match: if_match_value(input.if_match.as_ref()),
                }
            };
            let r = self.propose(&cx, request).await?;
            match r {
                RaftResponse::Deleted { .. } => {
                    let mut resp = S3Response::new(DeleteObjectOutput::default());
                    resp.status = Some(http::StatusCode::NO_CONTENT);
                    Ok(resp)
                }
                RaftResponse::PreconditionFailed => Err(errors::plain(
                    S3ErrorCode::PreconditionFailed,
                    if moved_only {
                        "the current version is not the mover's copy"
                    } else {
                        "If-Match failed"
                    },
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
                self.quota_precheck(&cx, &input.bucket, Some(&input.key), src.size.get())
                    .await?;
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
                user_meta: own_meta(
                    if replace {
                        user_meta(&input.metadata)
                    } else {
                        src.user_meta.clone()
                    },
                    cx.caller.operator(),
                ),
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
            let quota = self.quota_of(&input.bucket);
            let if_match = if_match_value(input.if_match.as_ref());
            let if_none_match_any = none_match_any(input.if_none_match.as_ref());
            let r = if meta.chunks.len() > placed::ONE_ENTRY_CHUNKS {
                // a multipart object over 8 GiB has more chunk refs than one entry carries: the
                // copy is built in parts, as a multipart upload is
                placed::put_in_parts(
                    &self.node,
                    cx.caller.share(),
                    &input.bucket,
                    &input.key,
                    &meta,
                    if_match,
                    if_none_match_any,
                    quota,
                )
                .await
                .map_err(|e| self.node_err(&cx, e))?
            } else {
                self.propose(
                    &cx,
                    RaftRequest::Put {
                        bucket: input.bucket,
                        key: input.key,
                        meta,
                        if_match,
                        if_none_match_any,
                        quota,
                    },
                )
                .await?
            };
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
            let url_encode = wants_url_encoding(&input.encoding_type);
            let enc = |s: &str| list_key(s, url_encode);
            let key_count = (page.entries.len() + page.common_prefixes.len()) as i32;
            let (contents, common) = list_body(&page, url_encode);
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
            let url_encode = wants_url_encoding(&input.encoding_type);
            let enc = |s: &str| list_key(s, url_encode);
            let (contents, common) = list_body(&page, url_encode);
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
        // What the quota counts and the quota: for the owner the bytes the drive holds (the
        // stored bytes and the unfinished uploads' parts) with the node's signed word on them;
        // for a share's credential what its share holds and its cap (S14), with no word on the
        // drive.
        let bucket = req.input.bucket.to_string();
        let st = self.node.control.get();
        // K5-1: a usage that does not read answers 503; no proof is signed for a 0 that was
        // never counted
        let (used, quota, proof) = match cx.caller.share() {
            Some(share) => (
                match self.node.share_held(&bucket, share).await {
                    Ok(h) => h,
                    Err(e) => return self.done(&cx, Err(self.unread(&cx, e))),
                },
                st.share_grant(share).map_or(0, |g| g.cap_bytes.to_i64()),
                None,
            ),
            None => {
                let node_id = i64::try_from(self.node.cfg.node_id).unwrap_or(i64::MAX);
                let now = crate::util::now();
                // a node behind its leader signs no word: the token server takes this statement
                // for a downgrade, and the node's own metrics give no bound on its lag (the log
                // within 64 of ITS OWN last entry says nothing of the leader's). The leader is
                // asked, before the read, so the state read is at least as new (REVIEW28 B5-5).
                let current = super::repair::caught_up_with_leader(&self.node).await;
                // the bytes held and the retained bytes as the write gate counts them; either
                // unread signs nothing and answers 503 (K5-1, K1-3)
                // both from one state of meta.db
                let (b, snap) = (bucket.clone(), st.clone());
                let keys = self.node.store_keys.clone();
                let read = self
                    .node
                    .sm
                    .read(move |db| {
                        let held = super::held_in(db, &snap.snap, &b)?;
                        Ok((held, owner_usage_proof(db, node_id, &b, held, &keys, now)?))
                    })
                    .await;
                let (held, proof) = match read {
                    Ok((h, p)) => (h, current.then_some(p)),
                    Err(e) => return self.done(&cx, Err(self.unread(&cx, e))),
                };
                let quota = st
                    .bucket(&bucket)
                    .map(|b| b.quota_bytes.to_i64())
                    .unwrap_or(0);
                (held, quota, proof)
            }
        };
        for (name, value) in usage_headers(used, quota, proof) {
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
            // a key that only adds finds its own uploads again by their ids, and no other's
            let mark = cx.caller.upload_mark();
            let upload_id = azlin_proto::random_id(mark.as_deref().unwrap_or("u_"));
            let r = self
                .propose(
                    &cx,
                    RaftRequest::MultipartCreate {
                        bucket: input.bucket.clone(),
                        key: input.key.clone(),
                        upload_id: upload_id.clone(),
                        content_type: input.content_type.map(|c| c.to_string()),
                        user_meta: own_meta(user_meta(&input.metadata), cx.caller.operator()),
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
            // None: no Content-Length, as for PutObject
            let sent_length = input.content_length.map(|n| n.max(0) as u64);
            let declared = sent_length.unwrap_or(0);
            if too_large_for_one_put(declared) {
                return Err(self.azlin(
                    &cx,
                    AzlinError::ObjectTooLarge,
                    "part too large (max 5 GiB)",
                ));
            }
            let early = match self
                .upload_of(&cx, &input.bucket, &input.upload_id, &input.key)
                .await
            {
                Ok(_) => {
                    self.quota_precheck(&cx, &input.bucket, None, declared)
                        .await
                }
                Err(e) => Err(e),
            };
            let early = match early {
                Ok(()) => self
                    .write_slot(&cx, &input.bucket, said(sent_length))
                    .await
                    .map(Some),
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
            // charged to the bucket's bytes as it comes in
            let mut body = limits::metered(Self::body_stream(input.body), cx.meter(&input.bucket));
            let quota = self.quota_of(&input.bucket);
            let written = match placed::write_body(
                &self.node,
                &input.bucket,
                None,
                sent_length,
                quota,
                &mut body,
                MAX_PUT_SIZE,
                cx.caller.share(),
            )
            .await
            {
                Ok(w) => w,
                Err(e) => {
                    Self::drain_rest(&mut body, 16 << 20).await;
                    return Err(self.node_err(&cx, e));
                }
            };
            self.check_digests(&cx, &req.headers, input.content_md5.as_deref(), &written)
                .await?;
            let part = azlin_proto::raft::PartMeta {
                number: input.part_number as u32,
                size: written.size,
                etag: written.md5.clone(),
                chunks: written.chunks.clone(),
                at: now(),
            };
            let commit = written.part_request(input.bucket, input.upload_id, part);
            self.crash_point(&cx, "before_commit", Some(&written))
                .await?;
            let r = match self.propose(&cx, commit).await {
                Ok(r) => r,
                Err(e) => {
                    written.abort(&self.node).await;
                    return Err(e);
                }
            };
            self.crash_point(&cx, "after_commit", None).await?;
            if !matches!(r, RaftResponse::Written { .. }) && written.session.is_none() {
                written.abort(&self.node).await;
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
        let moved_only = req.headers.contains_key(azlin_proto::raft::IF_MOVED_HEADER);
        let held = req.extensions.get::<auth::IndexCommit>().copied();
        let r = async {
            let input = req.input;
            let up = self
                .upload_of(&cx, &input.bucket, &input.upload_id, &input.key)
                .await;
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
            let location = format!(
                "{}/{}/{}",
                self.node.public_url(),
                input.bucket,
                azlin_proto::sigv4::uri_encode(&input.key, false)
            );
            let up = match up {
                Ok(up) => up,
                Err(e) => {
                    // the upload is gone: completed before, if the object is the one these parts make
                    let etag = super::meta::db::parts_etag(&parts).unwrap_or_default();
                    let own = cx.caller.owns_upload(&input.upload_id);
                    let known = *e.code() == S3ErrorCode::NoSuchUpload && own;
                    if known {
                        if let Some(m) = self
                            .added_before(&cx, &input.bucket, &input.key, None, &etag)
                            .await?
                        {
                            return Ok(S3Response::new(CompleteMultipartUploadOutput {
                                bucket: Some(input.bucket),
                                key: Some(input.key),
                                e_tag: Some(etag_header(&m.etag)),
                                location: Some(location),
                                ..Default::default()
                            }));
                        }
                    }
                    return Err(e);
                }
            };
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
            // an owner's index commit on a drive that takes no writes: within the drive's line
            let size = complete_size(&up, &parts);
            let index_quota = self
                .index_quota(&cx, held.as_ref(), &input.bucket, &input.key, size)
                .await?;
            let quota = index_quota.unwrap_or_else(|| self.quota_of(&input.bucket));
            let complete = RaftRequest::MultipartComplete {
                bucket: input.bucket.clone(),
                key: input.key.clone(),
                upload_id: input.upload_id,
                parts,
                at: now(),
                if_match: if_match_value(input.if_match.as_ref()),
                if_none_match_any: must_be_new(&cx.caller, input.if_none_match.as_ref()),
                quota,
            };
            // a bucket move's late write replaces only the mover's copy (OD21)
            let complete = moved_write(complete, moved_only, cx.caller.operator())
                .map_err(|why| errors::plain(S3ErrorCode::AccessDenied, why, &cx.rid))?;
            let r = self.propose(&cx, complete).await?;
            let (_, etag, _, _) = self.written(&cx, r)?;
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
                    size: Some(p.size.to_i64()),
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
            let markers = (
                input.key_marker.as_deref(),
                input.upload_id_marker.as_deref(),
            );
            let rows = self
                .node
                .uploads_list(&input.bucket, &prefix, markers, max + 1)
                .await
                .map_err(|e| self.unread(&cx, e))?;
            let page = upload_page(&rows, max);
            let uploads: Vec<MultipartUpload> = page
                .shown
                .iter()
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
                key_marker: input.key_marker.clone(),
                upload_id_marker: input.upload_id_marker.clone(),
                is_truncated: Some(page.next.is_some()),
                next_key_marker: page.next.map(|(_, key)| key.to_string()),
                next_upload_id_marker: page.next.map(|(id, _)| id.to_string()),
                max_uploads: Some(max as i32),
                uploads: Some(uploads),
                ..Default::default()
            }))
        }
        .await;
        self.done(&cx, r)
    }
}

/// One page of ListMultipartUploads, cut from the rows read after the markers.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UploadPage<'a> {
    /// The uploads shown, at most `max` of them.
    pub shown: &'a [(String, String, i64)],
    /// When more follow, the `(upload id, key)` of the last upload shown: the next page's
    /// `NextUploadIdMarker` and `NextKeyMarker`.
    pub next: Option<(&'a str, &'a str)>,
}

/// The page `max` uploads wide of `rows`, which were read one past it (`max + 1` after the markers):
/// the uploads to show, and, if a row was left over, the markers that continue after the last upload
/// shown. A listing that says it is truncated without them lets a client read the same first page
/// for ever (REVIEW28 B6-8).
pub(crate) fn upload_page(rows: &[(String, String, i64)], max: usize) -> UploadPage<'_> {
    let shown = rows.get(..max).unwrap_or(rows);
    let next = (rows.len() > max)
        .then(|| shown.last())
        .flatten()
        .map(|(id, key, _)| (id.as_str(), key.as_str()));
    UploadPage { shown, next }
}

/// An object body: the data path's channel as a `Stream` (`Send + Sync`, as s3s wants). The second
/// field is never read; it keeps the key's request slot taken until the body is sent.
/// The S3 front as the listeners serve it: s3s, and after it the refusals s3s answers by itself
/// named in `x-azlin-error` too. A HEAD's answer has no body to carry the S3 code, so without the
/// header a client cannot tell a clock that is off from any other 403.
#[derive(Clone)]
pub struct Front(
    pub s3s::service::S3Service,
    /// The node's cluster map, for the epoch a client's `x-azlin-map` names; none in tests of the
    /// front alone.
    pub Option<Arc<dyn crate::s3d::cluster::shards::MapView>>,
    /// What a request body may do before the front cuts it (`guard_body`): [`limits::S3_BODY`]
    /// on a node; a test of the cut gives a short one.
    pub Budget,
);

/// What a client's `x-azlin-map` epoch asks of this node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapAnswer {
    /// The client's map is this node's (or it named none): the request goes on.
    Serve,
    /// The client's map is older: answer 409 with this node's epoch and hash (`<epoch> <hex>`).
    Stale(String),
    /// The client names a newer epoch than this node took: fetch it, and go on.
    Newer(u64),
}

/// The answer to a client's `x-azlin-map` header against the map this node `held` (its epoch
/// and hash). A header that names no epoch, or a node without a map yet, lets the request go on.
pub fn map_epoch_answer(header: Option<&str>, held: Option<(u64, MapHash)>) -> MapAnswer {
    let (Some(asked), Some((epoch, hash))) =
        (header.and_then(|h| h.trim().parse::<u64>().ok()), held)
    else {
        return MapAnswer::Serve;
    };
    match asked.cmp(&epoch) {
        std::cmp::Ordering::Less => MapAnswer::Stale(format!("{epoch} {hash}")),
        std::cmp::Ordering::Equal => MapAnswer::Serve,
        std::cmp::Ordering::Greater => MapAnswer::Newer(asked),
    }
}

/// The 409 for a client whose map is older than this node's: the node's epoch and hash in
/// `x-azlin-map`, `map_stale` in `x-azlin-error`, the S3 code `AzlinMapStale`.
fn stale_map(newer: &str) -> s3s::HttpResponse {
    let (status, code) = AzlinError::MapStale.s3();
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error><Code>{code}</Code><Message>the map is at epoch {newer}: fetch it and send again</Message></Error>"
    );
    let mut resp = http::Response::new(s3s::Body::from(body));
    *resp.status_mut() = http::StatusCode::from_u16(status).unwrap_or(http::StatusCode::CONFLICT);
    let headers = resp.headers_mut();
    if let Ok(v) = http::HeaderValue::from_str(newer) {
        headers.insert("x-azlin-map", v);
    }
    headers.insert(
        "x-azlin-error",
        http::HeaderValue::from_static(AzlinError::MapStale.as_str()),
    );
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/xml"),
    );
    resp
}

/// The 426 for an app below the services' minimum (its `x-azlin-client` hello): `client_too_old`
/// in `x-azlin-error`, the contract to speak in `x-azlin-min-contract`, the version to reach in
/// `x-azlin-min-version` when its app has one. `None` lets the request go on, also one without
/// a hello (no app: rclone, a browser on a presigned link).
fn client_too_old(hello: Option<&http::HeaderValue>) -> Option<s3s::HttpResponse> {
    // a hello that is not text reads as one that does not read
    let text = hello.map(|v| v.to_str().unwrap_or("\u{fffd}"));
    let old = azlin_proto::errors::client_too_old(text)?;
    let (status, code) = AzlinError::ClientTooOld.s3();
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error><Code>{code}</Code><Message>this app is too old for this service: update it (contract {} at least)</Message></Error>",
        old.min_contract
    );
    let mut resp = http::Response::new(s3s::Body::from(body));
    *resp.status_mut() =
        http::StatusCode::from_u16(status).unwrap_or(http::StatusCode::UPGRADE_REQUIRED);
    let headers = resp.headers_mut();
    headers.insert(
        "x-azlin-error",
        http::HeaderValue::from_static(AzlinError::ClientTooOld.as_str()),
    );
    headers.insert(
        "x-azlin-min-contract",
        http::HeaderValue::from(old.min_contract),
    );
    if let Some(version) = old.min_version {
        if let Ok(v) = http::HeaderValue::from_str(&version.to_string()) {
            headers.insert("x-azlin-min-version", v);
        }
    }
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/xml"),
    );
    Some(resp)
}

impl Front {
    /// Answers a request, and lets a page in a browser read the answer where it may ([`pages`]).
    pub async fn call(
        &self,
        req: http::Request<s3s::Body>,
    ) -> Result<s3s::HttpResponse, s3s::HttpError> {
        if let Some(answer) = pages::preflight(&req) {
            return Ok(answer);
        }
        let open = pages::may_read(req.method(), req.uri().query());
        let mut answer = self.answer(req).await?;
        if open {
            pages::let_read(answer.headers_mut());
        }
        Ok(answer)
    }

    async fn answer(
        &self,
        req: http::Request<s3s::Body>,
    ) -> Result<s3s::HttpResponse, s3s::HttpError> {
        if let Some(refused) = client_too_old(req.headers().get(azlin_proto::errors::CLIENT_HEADER))
        {
            return Ok(refused);
        }
        // the client's map against this node's: an older one gets the newer epoch, a newer one
        // is fetched (the design's lazy propagation of maps)
        if let Some(maps) = &self.1 {
            let asked = req
                .headers()
                .get("x-azlin-map")
                .and_then(|v| v.to_str().ok());
            match map_epoch_answer(asked, maps.current()) {
                MapAnswer::Stale(newer) => return Ok(stale_map(&newer)),
                MapAnswer::Newer(epoch) => maps.saw_newer(epoch),
                MapAnswer::Serve => {}
            }
        }
        // the skew is judged on the node's own clock, the one its leases, credentials and
        // retention read: s3s's check reads the system clock, so a node whose clock is off (a dev
        // offset, chaos clock-skew) took requests it must refuse (CHAOSBLOCK28)
        if let Some(refused) = skew_refusal(&req, now()) {
            return Ok(refused);
        }
        self.0.call(req).await
    }
}

/// The answer to a request signed past the allowed skew of `now`: 403 `RequestTimeTooSkewed`,
/// named `clock_skew` in `x-azlin-error` so a client tells it from expired credentials (a HEAD's
/// answer has no body to carry the code); none for a request in time or not signed.
fn skew_refusal<B>(req: &http::Request<B>, now: i64) -> Option<s3s::HttpResponse> {
    if !signed_at(req).is_some_and(|(at, presigned)| skewed(at, now, presigned)) {
        return None;
    }
    let body = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error><Code>RequestTimeTooSkewed</Code><Message>The difference between the request time and the server's time is too large.</Message></Error>";
    let mut resp = http::Response::new(s3s::Body::from(body.to_string()));
    *resp.status_mut() = http::StatusCode::FORBIDDEN;
    let headers = resp.headers_mut();
    headers.insert(
        "x-azlin-error",
        http::HeaderValue::from_static(AzlinError::ClockSkew.as_str()),
    );
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/xml"),
    );
    Some(resp)
}

impl hyper::service::Service<http::Request<hyper::body::Incoming>> for Front {
    type Response = s3s::HttpResponse;
    type Error = s3s::HttpError;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;

    fn call(&self, req: http::Request<hyper::body::Incoming>) -> Self::Future {
        let front = self.clone();
        Box::pin(async move {
            // an answer before the body was read goes out after it (`linger`), so a refusal is
            // read by the client, not reset under it
            let expect_continue = linger::expects_continue(req.headers());
            let (parts, body) = req.into_parts();
            let (body, left) = linger::share(body);
            // every request body is judged from its first read, whoever reads it (X-AR4-14)
            let (body, cut) = guard_body(body, front.2);
            let answer = front.call(http::Request::from_parts(parts, body)).await;
            let answer = cut_answer(answer, &cut);
            // the rest of a body that was cut is not read: it is the sender the node just gave up
            // on, and the drain would hold the connection for up to `linger::DRAIN_WAIT` more
            if cut.get().is_none() {
                left.drain(expect_continue).await;
            }
            answer
        })
    }
}

/// `body` as s3s reads it, judged against `budget` from the first time it is read (X-AR4-14, REVIEW28 B6-1):
/// by whoever reads it, a PUT's handler or s3s itself for an XML body (DeleteObjects,
/// CompleteMultipartUpload), which had no limit of time at all. A body that goes over is counted
/// ([`limits::BODY_CUTS`]) and told to the flag.
fn guard_body<B>(body: B, budget: Budget) -> (s3s::Body, CutFlag)
where
    B: http_body::Body<Data = Bytes> + Send + Sync + Unpin + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let metered = Metered::new(body, budget).on_cut(limits::body_cut);
    let flag = metered.flag();
    (s3s::Body::http_body(metered), flag)
}

/// The answer to a request whose body the front cut. Where s3s was reading the body when it went
/// over its budget (an XML body), s3s answers `InternalError` for the error it met, and a node that
/// counts 5xx answers as its own faults would count every slow client as one; the answer is the
/// cut's ([`errors::cut_words`]), the one a PUT's handler gives for the same cut.
fn cut_answer(
    answer: Result<s3s::HttpResponse, s3s::HttpError>,
    cut: &CutFlag,
) -> Result<s3s::HttpResponse, s3s::HttpError> {
    match (answer, cut.get()) {
        (Ok(resp), Some(over)) if resp.status().is_server_error() => Ok(cut_refusal(over)),
        (answer, _) => answer,
    }
}

/// The S3 error answer for a request body cut for going over its budget.
fn cut_refusal(over: Over) -> s3s::HttpResponse {
    let (code, words) = errors::cut_words(over);
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error><Code>{}</Code><Message>{words}</Message></Error>",
        code.as_str()
    );
    let mut resp = http::Response::new(s3s::Body::from(body));
    *resp.status_mut() = code.status_code().unwrap_or(http::StatusCode::BAD_REQUEST);
    resp.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/xml"),
    );
    resp
}

/// When a SigV4 request says it was signed, and whether it is a presigned link: its
/// `x-amz-date` header, or a presigned URL's `X-Amz-Date`.
fn signed_at<B>(req: &http::Request<B>) -> Option<(i64, bool)> {
    if let Some(v) = req.headers().get("x-amz-date") {
        return v
            .to_str()
            .ok()
            .and_then(azlin_proto::time::parse_iso)
            .map(|at| (at, false));
    }
    req.uri()
        .query()?
        .split('&')
        .find_map(|kv| kv.strip_prefix("X-Amz-Date="))
        .and_then(azlin_proto::time::parse_iso)
        .map(|at| (at, true))
}

/// Whether a request signed at `at` is past the skew the front allows at `now`, the check s3s
/// refuses it with (`RequestTimeTooSkewed`): either way for a request signed in its headers; for
/// a presigned link only a date in the future, as s3s checks it (an old link is refused for its
/// expiry or its scope, never for a clock: TESTREVIEW27 front_tests.rs:201).
fn skewed(at: i64, now: i64, presigned: bool) -> bool {
    let allowed = MAX_SKEW_SECS.get();
    if presigned {
        at > now && at.abs_diff(now) > allowed
    } else {
        now.abs_diff(at) > allowed
    }
}

struct RecvStream {
    /// The first piece, read before the response's headers were sent.
    first: Option<Bytes>,
    /// The pieces after it, in order.
    rx: tokio::sync::mpsc::Receiver<Result<Bytes, NodeError>>,
    /// The key's request slot: held until the body is sent, never read.
    _slot: Option<limits::KeySlot>,
    /// One of the node's read streams ([`limits::reads`]): held as long, never read.
    _read: limits::WriteSlot,
    /// How fast the client takes the pieces, against [`limits::S3_GET`].
    meter: azlin_proto::budget::Meter,
    /// What the meter counts on: it does not run while the stream waits for the node to read the
    /// next piece (X-DELTA-NODE-DATA-22: the time the disks took was charged to the client, and a
    /// node whose disks were slow cut the clients it was slow for).
    clock: Clock,
    /// The pool `_read` is from, to see whether the node's read streams are short.
    pool: &'static limits::WriteSlots,
    /// Cut for reading too slowly: the body is over.
    cut: bool,
}

impl RecvStream {
    /// The stream of a GET: `first` and then what `rx` brings, held to [`limits::S3_GET`] with
    /// the slots it holds, `read` out of `pool`.
    fn new(
        first: Option<Bytes>,
        rx: tokio::sync::mpsc::Receiver<Result<Bytes, NodeError>>,
        slot: Option<limits::KeySlot>,
        read: limits::WriteSlot,
        pool: &'static limits::WriteSlots,
    ) -> RecvStream {
        RecvStream {
            first,
            rx,
            _slot: slot,
            _read: read,
            meter: azlin_proto::budget::Meter::new(
                limits::S3_GET,
                azlin_proto::units::Millis::ZERO,
            ),
            clock: Clock::start(),
            pool,
            cut: false,
        }
    }
}

impl futures::Stream for RecvStream {
    type Item = Result<Bytes, NodeError>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use std::task::Poll;
        if self.cut {
            return Poll::Ready(None);
        }
        let piece = match self.first.take() {
            Some(b) => b,
            None => match self.rx.poll_recv(cx) {
                Poll::Ready(Some(Ok(b))) => b,
                // the node has not read the next piece yet: the wait is its time, not the client's
                Poll::Pending => {
                    self.clock.stop();
                    return Poll::Pending;
                }
                other => return other,
            },
        };
        self.clock.go();
        let n = azlin_proto::units::ByteSize::of_len(piece.len());
        let now = self.clock.now();
        if let Err(over) = self.meter.took(n, now) {
            // A client that takes a frame a minute holds a read stream for a day (REVIEW28 B6-1).
            // Judged once a window, and only while the node's read streams are short (an eighth or
            // fewer free): an idle node never cuts a slow reader. The client retries a range.
            if over != Over::TooSlow || self.pool.free() <= self.pool.total() / 8 {
                self.cut = true;
                limits::read_cut(over);
                return Poll::Ready(Some(Err(NodeError::Body(read_cut_words(over)))));
            }
        }
        Poll::Ready(Some(Ok(piece)))
    }
}

/// What a GET stream that was cut is told (a log line: the body breaks off, its headers went).
fn read_cut_words(over: Over) -> String {
    match over {
        Over::TooSlow => {
            "the client reads too slowly while the node's read streams are short".to_string()
        }
        other => format!("the GET stream went over its budget: {}", other.name()),
    }
}
