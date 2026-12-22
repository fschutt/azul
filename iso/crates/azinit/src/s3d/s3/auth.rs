//! S3 authentication and authorization: temporary credentials, checked without state against the
//! block-secret epochs; long-lived keys from the cached `access_keys`; revocations, bucket checks,
//! read-only credentials and blocked objects. The checked [`Caller`] reaches the operations through
//! the request extensions.
//!
//! A key that only adds ([`Perms::Wo`]: a server's that makes backups) is judged by a list of its
//! own ([`only_adds_refusal`]), before anything else is asked: what is not on the list is refused,
//! so an operation added later is refused to it until somebody writes it down there.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use azlin_proto::control::{BucketOp, CredentialKind, DriveAccess, LinkBlock};
use azlin_proto::creds::{self, KeyRights, Perms, Principal, LONG_LIVED_PREFIX, TEMP_PREFIX};
use azlin_proto::errors::AzlinError;
use azlin_proto::raft::{QuotaCheck, StoredBytes};
use s3s::access::{S3Access, S3AccessContext};
use s3s::auth::{S3Auth, SecretKey};
use s3s::path::S3Path;
use s3s::{S3Error, S3ErrorCode, S3Result};

use super::{errors, limits};
use crate::s3d::control::Control;
use crate::s3d::Node;
use crate::util::now;

/// s3s's authentication and access hooks for this node.
pub struct Auth {
    /// The node: its control cache (keys, buckets, revocations), its request ids, its peers'
    /// endpoints and whether it drains ([`AuthNode`]).
    pub node: Arc<dyn AuthNode>,
}

/// What the S3 hooks ([`Auth`]) read of their node, and nothing more: the node itself, or in the
/// tests a control cache installed from a fixture snapshot, so the real hooks run in-process.
pub trait AuthNode: Send + Sync {
    /// The control cache: keys, buckets, revocations, shares, link blocks, freshness, the fence.
    fn control(&self) -> &Control;
    /// The id of the next request.
    fn request_id(&self) -> String;
    /// The block's other endpoints, offered with a refusal another node may not give.
    fn endpoints(&self) -> Vec<String>;
    /// Whether the node drains (it takes no writes).
    fn draining(&self) -> bool;
}

impl AuthNode for Node {
    fn control(&self) -> &Control {
        &self.control
    }
    fn request_id(&self) -> String {
        self.next_request_id()
    }
    fn endpoints(&self) -> Vec<String> {
        self.alt_endpoints()
    }
    fn draining(&self) -> bool {
        self.draining.load(Ordering::Relaxed)
    }
}

/// Who is calling, as the operations see it.
#[derive(Debug, Clone)]
pub struct Caller {
    /// The checked temporary credential, with its prefix. None for a long-lived key.
    pub principal: Option<Principal>,
    /// The bucket the credential is for: from the temporary credential, or from the long-lived
    /// key's row.
    pub bucket: String,
    /// Read-write, read-only or only adding.
    pub perms: Perms,
    /// The access key ID the request was signed with.
    pub key: String,
    /// The folder a long-lived key is held to ([`KeyRights::prefix`]).
    pub folder: Option<String>,
}

impl Caller {
    /// The key prefix the credential is limited to (access links, a long-lived key's folder), `None`
    /// for the whole bucket.
    pub fn prefix(&self) -> Option<&str> {
        match self.principal.as_ref() {
            Some(p) => p.prefix.as_deref(),
            None => self.folder.as_deref(),
        }
    }

    /// What the ids of the uploads this caller starts begin with, for a key that only adds: the
    /// key's own mark. Another key's upload is none of its business ([`Caller::owns_upload`]), also
    /// when it learned the id.
    pub fn upload_mark(&self) -> Option<String> {
        self.perms.only_adds().then(|| {
            let id = azlin_proto::sha256(format!("azlin-upload-of-v1:{}", self.key).as_bytes());
            let mark: String = azlin_proto::hex(&id).chars().take(16).collect();
            format!("w_{mark}_")
        })
    }

    /// Whether the caller may use the upload `upload_id`: any of its bucket, or for a key that only
    /// adds one it started itself.
    pub fn owns_upload(&self, upload_id: &str) -> bool {
        self.upload_mark()
            .is_none_or(|mark| upload_id.starts_with(&mark))
    }

    /// The share whose credential this is (S14): its writes are charged to it.
    pub fn share(&self) -> Option<&str> {
        self.principal
            .as_ref()
            .and_then(|p| azlin_proto::control::share_of_member(p.member.as_deref()))
    }

    /// Whether this is an operator's credential ([`OPERATOR_PREFIX`]).
    pub fn operator(&self) -> bool {
        self.principal
            .as_ref()
            .and_then(|p| p.member.as_deref())
            .is_some_and(|m| m.starts_with(OPERATOR_PREFIX))
    }
}

/// Why a share's credential is refused (S14), if it is: its grant (only signed ones reach the
/// snapshot) must be accepted and not revoked, for the credential's bucket and prefix, and
/// writable for a read-write credential. A revoked share reads nothing from then on, whatever
/// its credentials' lifetime.
pub fn share_refusal(
    grant: Option<&azlin_proto::control::ShareGrant>,
    p: &Principal,
) -> Option<&'static str> {
    let Some(g) = grant else {
        return Some("no such share");
    };
    if !g.live() {
        return Some("this share was revoked");
    }
    if g.bucket != p.bucket || p.prefix.as_deref() != Some(g.prefix.as_str()) {
        return Some("the credential does not match its share");
    }
    if p.perms.can_write() && !g.writable() {
        return Some("this share is read-only");
    }
    None
}

/// Whether `key` is inside the granted prefix (`None`: the whole bucket).
pub fn key_in_scope(granted: Option<&str>, key: &str) -> bool {
    granted.is_none_or(|p| key.starts_with(p))
}

/// Whether a listing of `prefix` stays inside the granted prefix: it names the granted prefix or one
/// under it (a shorter one would list the neighbours' names).
pub fn prefix_in_scope(granted: Option<&str>, prefix: &str) -> bool {
    granted.is_none_or(|p| prefix.starts_with(p))
}

/// Whether the upload made for `upload_key` may be used through `key`: an upload id names one key,
/// another key finds no such upload (as on AWS).
pub fn upload_for_key(upload_key: &str, key: &str) -> bool {
    upload_key == key
}

/// Whether `key` of `bucket` was disabled after a report (a link block not lifted).
pub fn link_blocked(blocks: &[LinkBlock], bucket: &str, key: &str) -> bool {
    blocks.iter().any(|lb| {
        lb.bucket == bucket && lb.object_key.as_deref() == Some(key) && lb.lifted_at.is_none()
    })
}

/// Why a CopyObject source is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRefusal {
    /// Outside the credential's prefix.
    OutsidePrefix,
    /// Disabled after a report: a copy would serve it again under a new key.
    LinkBlocked,
}

/// Why the copy source `key` of `bucket` is refused, if it is.
pub fn copy_source_refusal(
    granted: Option<&str>,
    blocks: &[LinkBlock],
    bucket: &str,
    key: &str,
) -> Option<SourceRefusal> {
    if !key_in_scope(granted, key) {
        return Some(SourceRefusal::OutsidePrefix);
    }
    if link_blocked(blocks, bucket, key) {
        return Some(SourceRefusal::LinkBlocked);
    }
    None
}

/// A key of an unknown generation makes the node poll the control plane before judging it, at
/// most once per this many seconds: the key is not checked yet, and anyone can send one.
pub const UNKNOWN_GENERATION_POLL_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(10);

/// Whether a request may force a control poll now; `last` is when the last one was forced. One
/// caller wins per `spacing` seconds (a clock that steps back wins nothing until it catches up).
pub fn take_poll_turn(last: &AtomicI64, now: i64, spacing: i64) -> bool {
    let prev = last.load(Ordering::Relaxed);
    if now.saturating_sub(prev) < spacing {
        return false;
    }
    last.compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

/// The secret of a key ID's epoch word, of the block the ID names (another block of the cluster
/// has its own, REVIEW27 R03). A word of a generation newer than every trusted one is a
/// rotation this node has not polled yet: it polls once first, one request per
/// [`UNKNOWN_GENERATION_POLL_SECS`]; the others are judged by the cache meanwhile.
async fn epoch_secret_for(control: &Control, block: u32, word: u32) -> Option<[u8; 32]> {
    static LAST_FORCED: AtomicI64 = AtomicI64::new(0);
    let st = control.get();
    if let Some(s) = st.epoch_secret_of(block, word, now()) {
        return Some(*s.secret.expose());
    }
    if !st.unknown_generation(word) {
        return None;
    }
    if !take_poll_turn(&LAST_FORCED, now(), UNKNOWN_GENERATION_POLL_SECS.to_i64()) {
        return None;
    }
    control.refresh_now().await;
    let st = control.get();
    st.epoch_secret_of(block, word, now())
        .map(|s| *s.secret.expose())
}

#[async_trait::async_trait]
impl S3Auth for Auth {
    async fn get_secret_key(&self, access_key: &str) -> S3Result<SecretKey> {
        if access_key.starts_with(TEMP_PREFIX) {
            let (block, epoch, _) = creds::parse_access_key_id(access_key)
                .map_err(|_| S3Error::new(S3ErrorCode::InvalidAccessKeyId))?;
            let secret = epoch_secret_for(self.node.control(), block, epoch)
                .await
                .ok_or_else(|| {
                    errors::named(
                        S3Error::with_message(
                            S3ErrorCode::InvalidAccessKeyId,
                            "unknown or expired epoch",
                        ),
                        AzlinError::SessionExpired,
                    )
                })?;
            return Ok(SecretKey::from(creds::secret_for(&secret, access_key)));
        }
        if access_key.starts_with(LONG_LIVED_PREFIX) {
            let st = self.node.control().get();
            if let Some((secret, _)) = st.access_key(access_key, now()) {
                return Ok(SecretKey::from(secret));
            }
        }
        Err(S3Error::new(S3ErrorCode::InvalidAccessKeyId))
    }
}

/// The code a refused session credential is named with in `x-azlin-error`: one that ran out
/// (or whose signing epoch ended) only needs a refresh, a revoked one a new sign-in. Other
/// refusals (a malformed or forged token) name nothing: they are no client's normal state.
pub fn cred_refusal(e: &creds::CredError) -> Option<AzlinError> {
    match e {
        creds::CredError::Expired | creds::CredError::Epoch => Some(AzlinError::SessionExpired),
        creds::CredError::Revoked => Some(AzlinError::CredentialsRevoked),
        _ => None,
    }
}

/// A dev build ([`crate::s3d::BUILD`], the `dev` feature): the wildcard key, CreateBucket,
/// `/admin/fault` and raw compaction exist only there (s3-tests, chaos). Decided by the build
/// alone: a release image has none whatever its environment says (`AZLIN_TEST_HOOKS` is no
/// longer read; ARCH27 RF7).
pub fn test_hooks() -> bool {
    crate::s3d::dev_build()
}

/// Whether a bucket is in a lockdown's delete pause at `now`: its `lockdown_until` is still
/// ahead. Nothing is deleted meanwhile.
pub fn delete_paused(lockdown_until: Option<i64>, now: i64) -> bool {
    lockdown_until.is_some_and(|until| until > now)
}

/// The seconds a lockdown's delete pause still holds at `now`, while it holds.
pub fn delete_pause_left(lockdown_until: Option<i64>, now: i64) -> Option<u64> {
    let until = lockdown_until.filter(|until| *until > now)?;
    u64::try_from(until - now).ok()
}

/// The code and sentence a write to a read-only bucket is refused with: each reason its own,
/// so a recovery's freeze never reads as a payment that did not come.
pub fn read_only_refusal(why: azlin_proto::control::ReadOnlyWhy) -> (AzlinError, &'static str) {
    use azlin_proto::control::ReadOnlyWhy;
    let sentence = match why {
        ReadOnlyWhy::Unpaid => "drive is read-only: its paid period ended",
        ReadOnlyWhy::LockdownPending => {
            "drive is read-only: its recovery code was used, the lockdown's notice runs"
        }
        ReadOnlyWhy::Operator | ReadOnlyWhy::Unknown => "drive is read-only for now",
        ReadOnlyWhy::Archived => ARCHIVED,
        ReadOnlyWhy::Moving => MOVE_FROZEN,
        ReadOnlyWhy::Closing => "drive is read-only: its owner closes it",
    };
    (why.code(), sentence)
}

/// What a request to a locked bucket is told.
pub const ARCHIVED: &str =
    "drive is locked: unpaid past its read-only time, its files are in offline storage";

/// Why a request to a bucket that is read-only for `read_only` is refused before anything else,
/// if it is: a locked bucket (unpaid past its read-only time) serves nothing - no read, no
/// listing, no presigned link - to anyone but the operator's credential (`operator`), which
/// copies its files out to offline storage and back in.
pub fn archived_refusal(
    read_only: Option<azlin_proto::control::ReadOnlyWhy>,
    operator: bool,
) -> Option<&'static str> {
    let why = read_only?;
    (!DriveAccess::ReadOnly(why).permits(BucketOp::Read) && !operator).then_some(ARCHIVED)
}

/// The read-only reason the write gate weighs: none for the operator's credential on a locked
/// bucket, whose writes bring its files back from offline storage.
pub fn gate_reason(
    read_only: Option<azlin_proto::control::ReadOnlyWhy>,
    operator: bool,
) -> Option<azlin_proto::control::ReadOnlyWhy> {
    read_only.filter(|why| !(operator && !DriveAccess::ReadOnly(*why).permits(BucketOp::Read)))
}

/// What the members of an operator's credential start with (`azctl` issues them, e.g. for
/// `drives delete-objects`): a banned drive's deletes of reported objects come from these. A
/// drive token's family never has such a member (the token server refuses the name).
pub const OPERATOR_PREFIX: &str = "ctl:";

/// Why a request to a banned bucket is refused, if it is. From the ban on: no writes and no
/// presigned links (a link presigned during the grace dies too). From `ban_until` on: nothing at
/// all. An operator's credential (`operator`) is never refused.
pub fn ban_refusal(
    ban_until: Option<i64>,
    op: &str,
    presigned: bool,
    operator: bool,
    now: i64,
) -> Option<&'static str> {
    let until = ban_until?;
    if operator {
        return None;
    }
    // the contract's table: banned within its grace, closed after it
    let access = if now >= until {
        DriveAccess::Closed
    } else {
        DriveAccess::Banned
    };
    if !access.permits(BucketOp::Read) {
        return Some("this drive is banned and its grace is over");
    }
    if presigned && !access.permits(BucketOp::Link) {
        return Some("this drive is banned: its links are disabled");
    }
    (!access.permits(bucket_op(op))).then_some("this drive is banned: it takes no writes")
}

/// What `op` does to a bucket, as the contract's table of drive states tells requests apart
/// ([`DriveAccess::permits`]): a delete, another write, or a read. An index commit is a write
/// here; a frozen drive takes it by [`index_commit`].
pub fn bucket_op(op: &str) -> BucketOp {
    if is_delete(op) {
        BucketOp::Delete
    } else if is_write(op) {
        BucketOp::Write
    } else {
        BucketOp::Read
    }
}

/// Whose credential `caller` is, as the contract tells them apart: one of the owner's devices
/// (read-write, or read-only as one minted while the drive took no writes), a share's or an
/// access link's, or anything else (the operator, a long-lived key).
pub fn credential_kind(caller: &Caller) -> CredentialKind {
    if caller.principal.is_none() {
        CredentialKind::Unknown
    } else if caller.share().is_some() || caller.prefix().is_some() {
        CredentialKind::Share
    } else if drive_member(caller) && caller.perms.can_write() {
        CredentialKind::MemberReadWrite
    } else if drive_member(caller) {
        CredentialKind::MemberReadOnly
    } else {
        CredentialKind::Unknown
    }
}

/// Whether a credential is a drive member's (one of the owner's devices): read-only only while
/// its drive was when it was minted. An access link's credential, a long-lived key or an
/// operator's credential is not, and is read-only by design.
fn drive_member(caller: &Caller) -> bool {
    let Some(principal) = caller.principal.as_ref() else {
        return false;
    };
    let Some(member) = principal.member.as_deref() else {
        return false;
    };
    principal.prefix.is_none() && !member.starts_with(OPERATOR_PREFIX)
}

/// What a write with read-only credentials is told on a bucket that takes writes, when it is
/// more than a refusal: a drive member's credentials were minted while the drive was read-only
/// (unpaid until its payment arrived), so they are stale and the client refreshes them. An
/// access link's credential, a long-lived key or an operator's credential is read-only by
/// design and refused as it is (`None`).
pub fn stale_credentials_refusal(caller: &Caller) -> Option<AzlinError> {
    drive_member(caller).then_some(AzlinError::CredentialsStale)
}

/// The operations of a key that only adds, all of them. ListParts and AbortMultipartUpload are for
/// the uploads the key started itself ([`Caller::owns_upload`]), and a PutObject or a completion
/// never replaces an object that is there (the state machine refuses it, `If-None-Match: *`).
pub const ONLY_ADDS_OPS: [&str; 6] = [
    "PutObject",
    "CreateMultipartUpload",
    "UploadPart",
    "CompleteMultipartUpload",
    "AbortMultipartUpload",
    "ListParts",
];

/// What a key that only adds is told for any other operation.
pub const ONLY_ADDS: &str = "this key only adds new objects";

/// What a key that only adds is told for a name it may not add.
pub const NOT_ADDABLE: &str = "this key does not add an object under that name";

/// Why the request `op` on `key` is refused to `caller` because its key only adds; `None` for every
/// other key, and for what such a key may do: the operations of [`ONLY_ADDS_OPS`], on a plain path
/// ([`creds::addable_key`]) in its folder. A key without a folder is none a master signs, and does
/// nothing.
pub fn only_adds_refusal(op: &str, key: Option<&str>, caller: &Caller) -> Option<&'static str> {
    if !caller.perms.only_adds() {
        return None;
    }
    if !ONLY_ADDS_OPS.contains(&op) {
        return Some(ONLY_ADDS);
    }
    let (Some(folder), Some(key)) = (caller.prefix(), key) else {
        return Some(ONLY_ADDS);
    };
    if folder.is_empty() || !key_in_scope(Some(folder), key) {
        return Some(OUTSIDE_PREFIX);
    }
    (!creds::addable_key(key)).then_some(NOT_ADDABLE)
}

/// Whether an operation only removes data: what the owner of an unpaid or operator-frozen
/// drive may still do. Deleting one version is a DeleteObject too.
pub fn is_delete(op: &str) -> bool {
    matches!(
        op,
        "DeleteObject" | "DeleteObjects" | "AbortMultipartUpload"
    )
}

/// What a bucket's read-only state and a lockdown's delete pause make of a write, before the
/// credential's own permission is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteGate {
    /// Neither stops it.
    Open,
    /// Refused with the code of the bucket's read-only reason ([`read_only_refusal`]).
    ReadOnly(azlin_proto::control::ReadOnlyWhy),
    /// A lockdown's delete pause, with the seconds it still holds.
    DeletePaused(u64),
}

/// How a write `op` meets a bucket that is read-only for `read_only` (`None`: writable) and in a
/// lockdown's delete pause until `lockdown_until`.
///
/// An unpaid drive takes no new data, but its owner still deletes: deleting never needs the
/// payment that did not come, and it is how an owner gets back under a smaller plan (rule V7).
/// An operator's freeze (`azctl bucket set --read-only`, a bucket move's final pass) takes its
/// owner's deletes the same way (RODEL25, OD21): the move's sweep after the switch deletes on the
/// new block what the old one deleted meanwhile, so no delete comes back there. A lockdown is
/// the exception: someone used the recovery code, and a thief who locked the owner out must
/// delete nothing, so its deletes wait out the pause and are told how long, and a freeze that
/// outlasts the pause still refuses them. A reason this build does not know holds everything.
pub fn write_gate(
    op: &str,
    read_only: Option<azlin_proto::control::ReadOnlyWhy>,
    lockdown_until: Option<i64>,
    now: i64,
) -> WriteGate {
    if op.starts_with("Delete") {
        if let Some(left) = delete_pause_left(lockdown_until, now) {
            return WriteGate::DeletePaused(left);
        }
    }
    // the contract's table decides what each read-only reason takes
    match read_only {
        Some(why) if !DriveAccess::ReadOnly(why).permits(bucket_op(op)) => WriteGate::ReadOnly(why),
        _ => WriteGate::Open,
    }
}

/// Whether a read-only credential may still run `op`: the owner's delete on an unpaid or an
/// operator-frozen drive. A drive member's credential is minted read-only while its drive is
/// unpaid (and an unpaid drive's bucket may be frozen by a move), so without this the deletes
/// [`write_gate`] lets through would be refused right after it.
pub fn read_only_owner_deletes(
    op: &str,
    read_only: Option<azlin_proto::control::ReadOnlyWhy>,
    caller: &Caller,
) -> bool {
    bucket_op(op) == BucketOp::Delete
        && read_only.is_some_and(|why| DriveAccess::ReadOnly(why).permits(BucketOp::Delete))
        && drive_member(caller)
}

/// An encrypted drive's index and the allowance a frozen drive's owner commits it within (the
/// contract's): everything under `.azlin/meta/`, 64 MiB past the bytes at the freeze, objects of
/// at most 64 MiB.
pub use azlin_proto::control::{is_index_key, INDEX_ALLOWANCE, INDEX_OBJECT_MAX, INDEX_PREFIX};

/// Whether a write the drive's state refuses passes as its owner's index commit - on an
/// encrypted drive a delete is one (a pack and its idx, a log entry, a larger manifest), then
/// the deletes of the file's `data/` objects: a PutObject or a multipart upload's completion of
/// an index key ([`is_index_key`]) from the owner's devices ([`CredentialKind::is_owner`]), on a
/// drive whose read-only reason takes index commits ([`BucketOp::IndexCommit`]: unpaid, the
/// operator's hold) and not in a bucket move's freeze (`frozen`). The operation takes it only
/// within the drive's allowance ([`index_put_fits`], [`IndexCommit`]); a part or a copy stores
/// bytes no commit names and is refused.
pub fn index_commit(
    op: &str,
    key: Option<&str>,
    read_only: Option<azlin_proto::control::ReadOnlyWhy>,
    frozen: bool,
    caller: &Caller,
) -> bool {
    matches!(op, "PutObject" | "CompleteMultipartUpload")
        && key.is_some_and(is_index_key)
        && !frozen
        && read_only.is_some_and(|why| DriveAccess::ReadOnly(why).permits(BucketOp::IndexCommit))
        && credential_kind(caller).is_owner()
}

/// Whether an owner's index commit of `new_len` bytes at `key`, replacing `replaced_len` (0:
/// none), fits a drive in `access` that stores `stored_now` bytes and stored `frozen_at` when it
/// turned read-only (`None`: not recorded yet, so nothing fits): the contract's
/// [`DriveAccess::takes_index_commit`].
pub fn index_put_fits(
    access: DriveAccess,
    credential: CredentialKind,
    key: &str,
    stored_now: u64,
    frozen_at: Option<u64>,
    replaced_len: u64,
    new_len: u64,
) -> bool {
    frozen_at.is_some_and(|frozen_at| {
        access.takes_index_commit(
            credential,
            key,
            stored_now,
            frozen_at,
            replaced_len,
            new_len,
        )
    })
}

/// A write the gate let through only as the owner's index commit ([`index_commit`]): the
/// operation refuses it with the drive state's own code unless it fits ([`index_put_fits`]),
/// and its write carries the drive's line as its quota.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexCommit {
    pub code: AzlinError,
    pub why: &'static str,
    /// The drive's state, as the contract's table names it.
    pub access: DriveAccess,
    /// Whose credential commits.
    pub credential: CredentialKind,
    /// What the drive stored when it turned read-only, as its block's leader recorded it.
    pub frozen_at: u64,
}

impl IndexCommit {
    /// The quota the commit's write carries: the drive's own, and never past its line.
    pub fn quota(&self, quota: QuotaCheck) -> QuotaCheck {
        index_quota(quota, azlin_proto::units::ByteSize::new(self.frozen_at))
    }
}

/// `quota` held to an index commit's line: never past `frozen_at` (what the drive stored at its
/// freeze) plus [`INDEX_ALLOWANCE`]. The front's [`IndexCommit::quota`] and the leader's stamp
/// ([`super::super::stamp_quota`]) take it from here, so concurrent commits stop at the line
/// (ARCH27 K1-6: the stamp put the plan quota back).
pub fn index_quota(quota: QuotaCheck, frozen_at: azlin_proto::units::ByteSize) -> QuotaCheck {
    let line = frozen_at.get().saturating_add(INDEX_ALLOWANCE);
    match quota {
        QuotaCheck::Enforce(StoredBytes(q)) => QuotaCheck::Enforce(StoredBytes(q.min(line))),
        exempt => exempt,
    }
}

/// The freeze bytes an index commit to `bucket` is held to ([`index_quota`]): `frozen` (what the
/// block's leader recorded at the freeze) while the bucket row is read-only for a reason that
/// takes its owner's index commits; none otherwise, and none before the leader recorded it.
pub fn index_frozen_at(
    snap: &azlin_proto::control::ControlSnapshot,
    frozen: Option<u64>,
    bucket: &str,
) -> Option<azlin_proto::units::ByteSize> {
    let row = snap.bucket(bucket).filter(|b| b.read_only)?;
    DriveAccess::ReadOnly(row.read_only_reason)
        .permits(BucketOp::IndexCommit)
        .then_some(frozen)
        .flatten()
        .map(azlin_proto::units::ByteSize::new)
}

/// Whether `op` is refused on the old copy of a moved bucket: the copy serves reads and lists,
/// and takes the clean-up deletes from the operator's credential (a move's `ctl:move`) only. A
/// client that has not refreshed would delete from the old copy alone, and the file would come
/// back from the new block (ST-20): it is told the bucket moved, and deletes there.
pub fn moved_copy_refuses(op: &str, operator: bool) -> bool {
    is_write(op) && !(operator && is_delete(op))
}

/// What a write to a bucket in a move's write freeze is told (403 `read_only_moving`, the
/// contract's [`azlin_proto::control::ReadOnlyWhy::Moving`]): a move can take long.
pub const MOVE_FROZEN: &str =
    "this drive is moving to other servers: its owner's deletes go on, other writes wait until the move is done";

/// Whether a bucket move's write freeze (`frozen`: its own knob on this bucket's block,
/// [`azlin_proto::control::bucket_freeze_key`]) holds `op`: every write but a delete (the
/// owner's deletes go on, RODEL25; the move's sweep makes them on the new block) and none of the
/// operator's credential (the mover). The bucket row's read-only state is not the freeze's: an
/// operator's own freeze, a lockdown or an unpaid period stays what it is (OD21).
pub fn move_freeze_refuses(op: &str, operator: bool, frozen: bool) -> bool {
    use azlin_proto::control::ReadOnlyWhy;
    frozen && !operator && !DriveAccess::ReadOnly(ReadOnlyWhy::Moving).permits(bucket_op(op))
}

/// What a request that names a key or prefix outside its credential's prefix is told.
pub const OUTSIDE_PREFIX: &str = "key outside the granted prefix";

/// A query's decoded `(name, value)` pairs, parsed the way s3s parses the query it verifies
/// (serde_urlencoded into pairs), so the names and values checked here are the ones s3s signed.
/// `None` for a query s3s cannot parse either.
fn query_pairs(q: &str) -> Option<Vec<(String, String)>> {
    serde_urlencoded::from_str::<Vec<(String, String)>>(q).ok()
}

/// Whether a request is query auth (a presigned URL): its query names `X-Amz-Signature` (SigV4) or
/// `Signature` (SigV2), in any case. The names are decoded as s3s decodes them ([`query_pairs`]),
/// so an encoded name (`X-Amz-%53ignature`) that s3s verifies as a presigned URL counts here too; a
/// query s3s cannot parse counts as presigned (s3s refuses it anyway).
pub fn is_presigned(query: Option<&str>) -> bool {
    let Some(q) = query else {
        return false;
    };
    let Some(pairs) = query_pairs(q) else {
        return true;
    };
    pairs.iter().any(|(k, _)| {
        k.eq_ignore_ascii_case("X-Amz-Signature") || k.eq_ignore_ascii_case("Signature")
    })
}

/// Whether an operation writes: what a read-only credential, a banned or unpaid drive, a moved bucket,
/// a stale control cache and a draining node refuse.
pub fn is_write(op: &str) -> bool {
    matches!(
        op,
        "PutObject"
            | "PostObject"
            | "DeleteObject"
            | "DeleteObjects"
            | "CopyObject"
            | "CreateMultipartUpload"
            | "UploadPart"
            | "UploadPartCopy"
            | "CompleteMultipartUpload"
            | "AbortMultipartUpload"
            | "PutObjectTagging"
            | "DeleteObjectTagging"
    )
}

fn session_token(cx: &S3AccessContext<'_>) -> Option<String> {
    if let Some(v) = cx
        .headers()
        .get("x-amz-security-token")
        .and_then(|v| v.to_str().ok())
    {
        return Some(v.to_string());
    }
    // Presigned URLs carry it in the query, decoded as s3s decoded (and verified) it.
    // A name given twice has no single signed value, as for s3s's own lookup.
    let pairs = query_pairs(cx.uri().query()?)?;
    let mut tokens = pairs
        .into_iter()
        .filter(|(k, _)| k == "X-Amz-Security-Token");
    let (_, token) = tokens.next()?;
    tokens.next().is_none().then_some(token)
}

/// The fence of a replaced node: once its `nodes` row is gone (`server add --replace`, `node
/// replace`) it answers every S3 request with ServiceUnavailable, so a lost server that comes back
/// never serves, nor takes writes for, the block its replacement now holds. A Turso outage does
/// not fence: only a poll that read the table and found no row sets `removed`.
pub fn fence(removed: bool, rid: &str) -> S3Result<()> {
    if removed {
        return Err(errors::plain(
            S3ErrorCode::ServiceUnavailable,
            "this node left its block (replaced); use the block's endpoint",
            rid,
        ));
    }
    Ok(())
}

#[async_trait::async_trait]
impl S3Access for Auth {
    async fn check(&self, cx: &mut S3AccessContext<'_>) -> S3Result<()> {
        let node = self.node.clone();
        let rid = node.request_id();
        fence(node.control().removed(), &rid)?;
        let alt = node.endpoints();
        let Some(creds) = cx.credentials() else {
            // No bucket is public: release images live in the control database, never in a bucket.
            return Err(errors::plain(
                S3ErrorCode::AccessDenied,
                "anonymous access is not allowed",
                &rid,
            ));
        };
        let access_key = creds.access_key.clone();
        if creds.access_key.starts_with(TEMP_PREFIX) {
            if let Ok((block, word, _)) = creds::parse_access_key_id(&creds.access_key) {
                // A rotation this node has not polled yet: poll before judging.
                let _ = epoch_secret_for(node.control(), block, word).await;
            }
        }
        let st = node.control().get();
        let t = now();
        let caller = if creds.access_key.starts_with(TEMP_PREFIX) {
            let (block, epoch, _) =
                creds::parse_access_key_id(&creds.access_key).map_err(|_| {
                    errors::plain(S3ErrorCode::InvalidAccessKeyId, "malformed key", &rid)
                })?;
            let secret = st.epoch_secret_of(block, epoch, t).ok_or_else(|| {
                errors::azlin(AzlinError::SessionExpired, "expired epoch", &alt, &rid)
            })?;
            let token = session_token(cx).ok_or_else(|| {
                errors::plain(
                    S3ErrorCode::AccessDenied,
                    "x-amz-security-token is required",
                    &rid,
                )
            })?;
            let principal = creds::verify(secret.secret.expose(), &creds.access_key, &token, t)
                .map_err(|e| match cred_refusal(&e) {
                    Some(code) => errors::azlin(code, format!("{e}"), &alt, &rid),
                    None => errors::plain(
                        S3ErrorCode::AccessDenied,
                        format!("invalid session token: {e}"),
                        &rid,
                    ),
                })?;
            // A known revocation refuses reads as well as writes. One made while this node cannot
            // reach Turso counts from its next good poll: the cache serves reads meanwhile (D54),
            // so a credential minted before it reads at most until it ends (12 h); writes stop
            // once the cache is a day old (ENTERPRISE27 n24).
            if creds::is_revoked(&principal, &st.snap.revocations) {
                return Err(errors::azlin(
                    AzlinError::CredentialsRevoked,
                    "this device was removed from the drive",
                    &alt,
                    &rid,
                ));
            }
            if let Some(id) = azlin_proto::control::share_of_member(principal.member.as_deref()) {
                if let Some(why) = share_refusal(st.share_grant(id), &principal) {
                    return Err(errors::azlin(
                        AzlinError::CredentialsRevoked,
                        why,
                        &alt,
                        &rid,
                    ));
                }
            }
            Caller {
                bucket: principal.bucket.clone(),
                perms: principal.perms,
                principal: Some(principal),
                key: creds.access_key.clone(),
                folder: None,
            }
        } else {
            let (_, row) = st.access_key(&creds.access_key, t).ok_or_else(|| {
                errors::plain(S3ErrorCode::InvalidAccessKeyId, "unknown key", &rid)
            })?;
            // a right this build does not know grants nothing: read as `ro` it would open every
            // object to a key that was signed for something else
            let rights = KeyRights::parse(&row.perms).ok_or_else(|| {
                errors::plain(
                    S3ErrorCode::AccessDenied,
                    "this node does not know the key's rights",
                    &rid,
                )
            })?;
            Caller {
                principal: None,
                bucket: row.bucket.clone(),
                perms: rights.perms,
                key: creds.access_key.clone(),
                folder: rights.prefix,
            }
        };
        // at most MAX_REQUESTS_PER_KEY in flight on one key; the slot is freed with the request
        let Some(slot) = limits::REQUESTS.try_enter(&access_key) else {
            return Err(errors::azlin(
                AzlinError::Unavailable,
                "too many requests in flight on this key",
                &alt,
                &rid,
            ));
        };
        let op = cx.s3_op().name().to_string();
        let (bucket, key) = match cx.s3_path() {
            S3Path::Root => (None, None),
            S3Path::Bucket { bucket } => (Some(bucket.to_string()), None),
            S3Path::Object { bucket, key } => (Some(bucket.to_string()), Some(key.to_string())),
        };
        // a key that only adds: its own short list, before the drive's state is told to it
        if let Some(why) = only_adds_refusal(&op, key.as_deref(), &caller) {
            return Err(errors::plain(S3ErrorCode::AccessDenied, why, &rid));
        }
        let wildcard = caller.bucket == "*" && test_hooks();
        if let Some(b) = &bucket {
            if *b != caller.bucket && !wildcard {
                // Not this key's bucket. A bucket that lives on another block gets a redirect hint.
                return Err(errors::plain(
                    S3ErrorCode::AccessDenied,
                    "this key does not grant access to that bucket",
                    &rid,
                ));
            }
            // A bucket this node does not know yet is usually a fresh signup: re-poll once before saying no.
            let st = if st.bucket(b).is_none() {
                node.control().refresh_now().await;
                node.control().get()
            } else {
                st
            };
            let Some(row) = st.bucket(b) else {
                return Err(errors::azlin(
                    AzlinError::WrongBlock,
                    "bucket is not on this block",
                    &alt,
                    &rid,
                ));
            };
            if row.deleted_at.is_some() {
                return Err(errors::plain(
                    S3ErrorCode::NoSuchBucket,
                    "bucket was deleted",
                    &rid,
                ));
            }
            // A banned drive: no writes and no presigned links from the ban on, nothing after its
            // grace. An operator's credential may still delete reported objects.
            let operator = caller.operator();
            let presigned = is_presigned(cx.uri().query());
            if let Some(why) = ban_refusal(row.ban_until, &op, presigned, operator, now()) {
                return Err(errors::azlin(AzlinError::DriveBanned, why, &alt, &rid));
            }
            // A locked drive: nothing at all but for the operator who moves its files.
            let read_only = row.read_only.then_some(row.read_only_reason);
            if let Some(why) = archived_refusal(read_only, operator) {
                return Err(errors::azlin(AzlinError::DriveArchived, why, &alt, &rid));
            }
            // the old copy of a moved bucket: reads and lists; the operator's clean-up deletes
            if st.snap.moved_away(b) && moved_copy_refuses(&op, operator) {
                return Err(errors::azlin(
                    AzlinError::WrongBlock,
                    "bucket moved to another block; the old copy serves reads only",
                    &alt,
                    &rid,
                ));
            }
            if is_write(&op) {
                // An unpaid or operator-frozen drive still takes its owner's deletes; a lockdown
                // keeps them paused (the client waits out what is left of the pause). See
                // write_gate.
                let read_only = gate_reason(read_only, operator);
                let frozen = st.snap.move_frozen(b, row.block_id);
                // the owner's index commit on a read-only drive (an encrypted drive's delete):
                // taken by the operation only within the drive's allowance (index_commit)
                let commit = index_commit(&op, key.as_deref(), read_only, frozen, &caller);
                let mut held = None;
                match write_gate(&op, read_only, row.lockdown_until, now()) {
                    WriteGate::Open => {}
                    WriteGate::ReadOnly(reason) => {
                        let (code, why) = read_only_refusal(reason);
                        // nothing fits before the leader recorded the bytes at the freeze
                        let Some(frozen_at) = st.frozen_bytes(b).filter(|_| commit) else {
                            return Err(errors::azlin(code, why, &alt, &rid));
                        };
                        held = Some(IndexCommit {
                            code,
                            why,
                            access: DriveAccess::ReadOnly(reason),
                            credential: credential_kind(&caller),
                            frozen_at,
                        });
                    }
                    WriteGate::DeletePaused(left) => {
                        return Err(errors::azlin_after(
                            AzlinError::DeletePaused,
                            "deletes are paused for 24 h after a lockdown",
                            azlin_proto::units::Secs::new(left),
                            &alt,
                            &rid,
                        ));
                    }
                }
                if !caller.perms.can_write()
                    && !caller.perms.only_adds()
                    && !read_only_owner_deletes(&op, read_only, &caller)
                    && held.is_none()
                {
                    if let Some(code) = stale_credentials_refusal(&caller) {
                        let why = "credentials from while the drive was read-only: refresh them";
                        return Err(errors::azlin(code, why, &alt, &rid));
                    }
                    return Err(errors::plain(
                        S3ErrorCode::AccessDenied,
                        "read-only credentials",
                        &rid,
                    ));
                }
                // a bucket move's write freeze, its own knob (OD21): read_only_moving, the owner's
                // deletes go on
                if move_freeze_refuses(&op, operator, frozen) {
                    let (code, why) = read_only_refusal(azlin_proto::control::ReadOnlyWhy::Moving);
                    return Err(errors::azlin(code, why, &alt, &rid));
                }
                if let Some(held) = held {
                    cx.extensions_mut().insert(held);
                }
            }
            if let Some(k) = &key {
                if !key_in_scope(caller.prefix(), k) {
                    return Err(errors::plain(
                        S3ErrorCode::AccessDenied,
                        OUTSIDE_PREFIX,
                        &rid,
                    ));
                }
                if link_blocked(&st.snap.link_blocks, b, k) {
                    return Err(errors::azlin(
                        AzlinError::LinkBlocked,
                        "this object was disabled after a report",
                        &alt,
                        &rid,
                    ));
                }
            }
        }
        if is_write(&op) {
            if !node.control().is_fresh() {
                return Err(errors::azlin(
                    AzlinError::Unavailable,
                    "control cache too old, writes refused",
                    &alt,
                    &rid,
                ));
            }
            if node.draining() {
                return Err(errors::azlin(
                    AzlinError::Maintenance,
                    "node is draining",
                    &alt,
                    &rid,
                ));
            }
        }
        // The bucket's share of this node: requests in flight, requests and bytes per second
        // (ENTERPRISE27 M23). Counted only once the request may touch the bucket, so nobody
        // else's requests spend it. The operator's moves and archive runs are not held to it.
        let slot = if caller.operator() {
            slot
        } else {
            let target = bucket.as_deref().unwrap_or(caller.bucket.as_str());
            let Some(held) = limits::BUCKET_REQUESTS.try_enter(target) else {
                return Err(errors::azlin_after(
                    AzlinError::Unavailable,
                    "too many requests in flight on this drive",
                    azlin_proto::units::Secs::new(1),
                    &[],
                    &rid,
                ));
            };
            let cfg = node.control().get();
            let rates = limits::Rates::parse(
                cfg.config("bucket_requests_per_sec"),
                cfg.config("bucket_bytes_per_sec"),
            );
            let carries = carries_body(&op);
            if let Err(secs) = limits::rates().admit(target, rates, limits::mono_now(), carries) {
                // no other endpoint is offered: every node of the block holds the drive to it
                return Err(errors::azlin_after(
                    AzlinError::Unavailable,
                    "this drive asks more of this node than its share; slow down",
                    azlin_proto::units::Secs::new(secs),
                    &[],
                    &rid,
                ));
            }
            slot.and(held)
        };
        cx.extensions_mut().insert(slot);
        cx.extensions_mut().insert(caller);
        cx.extensions_mut().insert(RequestId(rid));
        Ok(())
    }
}

/// Whether `op` carries a body its bucket's bytes pay for: a PUT's, a part's, a read's. The
/// bytes are charged as they pass ([`limits::metered`]).
pub fn carries_body(op: &str) -> bool {
    matches!(op, "PutObject" | "UploadPart" | "GetObject")
}

/// The request's id, handed to the operations next to the [`Caller`], for errors and logs.
#[derive(Debug, Clone)]
pub struct RequestId(pub String);
