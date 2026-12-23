//! Drives on the drive side (§10.1, §4.9, §18.7): signup, drive-token families rotated on every use,
//! the credential refresh with the endpoint and node list (§7.11, canary order D53), members, long-lived
//! keys, lockdown and restore. Nothing here knows who paid.

use azlin_contract::{
    members::{bridge_name, MemberName, BRIDGE_KIND, BRIDGE_MARK_LEN, BRIDGE_PREFIX},
    IdempotentScope,
};
use azlin_proto::control::{
    rows, semver_key, Bucket, ControlSnapshot, Holds, Node, NodeStatus, ReadOnlyWhy,
};
use azlin_proto::creds::{self, KeyRights, Perms};
use azlin_proto::hrana::{Check, HttpPost, Stmt, Tx, TxError, Value};
use azlin_proto::master::{AccessKeyFields, MasterKey};
use azlin_proto::rowsig::{FamilyRow, VerifiedFamily};
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_proto::{args, keys, rowsig};
use serde_json::{json, Value as J};

use crate::idempotent::{self, Committed, Guard, Kept, Once};
use crate::{
    db_err, pool, recovery, row_err, tiers, token_hash, ApiResult, Request, Response, Service,
};

pub(crate) mod entitlement;

/// A family unused this long opens nothing - unless its drive is paid or in its read-only grace. (A family nobody ever held
/// runs out much sooner, paid or not: [`JOIN_DEADLINE_SECS`].)
pub const FAMILY_IDLE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(90 * 86_400);
/// How long the family of a joining device waits for its first use (X-DELTA-KEYS5-5): the token of an "Add a device" whose
/// code never reached its device left a family that on a paid drive did not run out while the drive was paid - it showed on
/// the device list and counted toward [`DEVICES_MAX`] until a lockdown or a removal. After this a family nobody ever held
/// (its first token never presented) opens nothing and the tick deletes it, paid drive or not. The code carries no lifetime
/// of its own - a `JoinCode` holds the family's first token and the drive key's seal, and the seal is no clock - so the
/// deadline is the server's: a week - a code made and used in one sitting is far inside it, and a device set up within the
/// week still joins.
pub const JOIN_DEADLINE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(7 * 86_400);
/// The member of a drive's first family: a pool drive's (it waits in the pool for its signup), a sealed signup's (for the
/// buyer's app: 30 days, 120 for cash) and the family a recovery hand-over makes the owner's.
pub(crate) const OWNER_MEMBER: &str = "owner";
/// The start of a pick-up's member name (`pickup-<n>`, [`claim`]).
pub(crate) const PICKUP_PREFIX: &str = "pickup-";
/// How long an unpaid drive keeps writing after its period's end; then it is read-only (the
/// contract's, which the apps' reminders count with too).
pub const READ_ONLY_GRACE_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(azlin_contract::WRITABLE_GRACE_SECS as u64);
/// How many unrevoked token families (devices) a drive may have (RCONTROL17 RC18).
pub const DEVICES_MAX: i64 = 64;
pub const LOCKDOWN_PENDING_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(48 * 3600);
pub const LOCKDOWN_DELETE_PAUSE_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(24 * 3600);
const USED_HASHES_KEPT: usize = 20;
/// The member of the family a recovery-key lockdown makes, until its 48 h notice ends (D42).
pub const RECOVERY_PENDING: &str = "recovery-pending";

/// What a `recovery-pending` family gets from every drive-token route but the drive's status
/// (D42): the drive is handed over only when the notice ends, so its bucket - and the recovery
/// wrap in it, with the code the drive key - stays out of reach meanwhile, and nothing the family
/// could do then (members, keys, a lockdown by token, restores) happens before the owner's
/// devices had their 48 h to cancel.
pub(crate) fn lockdown_pending(drive: &Drive) -> Response {
    Response::json(
        403,
        json!({
            "error": "lockdown_pending",
            "message": "the drive is handed over when its 48 h notice ends",
            "pending_until": drive.lockdown_pending_until.map(azlin_proto::time::rfc3339),
        }),
    )
}

/// Refuses a `recovery-pending` member with [`lockdown_pending`]. Called after the token is
/// checked (a stranger learns nothing) and before anything is written or rotated (the pending
/// device keeps its token for the hand-over).
pub(crate) fn not_pending(drive: &Drive, member: &str) -> Result<(), Response> {
    if member == RECOVERY_PENDING {
        return Err(lockdown_pending(drive));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Drive {
    pub id: String,
    pub bucket: String,
    pub block_id: i64,
    pub tier: String,
    pub quota_bytes: i64,
    pub status: String,
    pub recovery_pubkey: Option<String>,
    /// The MAC of `recovery_pubkey` by a token master (AZLINSEC17 F25, `rowsig::recovery_msg`).
    pub recovery_mac: Option<String>,
    pub period_until: Option<i64>,
    pub lockdown_pending_until: Option<i64>,
    /// Its ban (CONTRACT ban v1), when a token master MAC'd it.
    pub ban: Option<crate::ban::Ban>,
    /// The version of its entitlement (WO-1): tier, quota, status and period are MAC'd at it.
    pub version: i64,
    /// The MAC of its entitlement ([`rowsig::drive_msg`]); none on a row from before it.
    pub mac: Option<String>,
}

impl Drive {
    /// The fields of the drive's entitlement (what its MAC covers).
    pub fn fields(&self) -> rowsig::DriveFields {
        rowsig::DriveFields {
            id: self.id.clone(),
            bucket: self.bucket.clone(),
            tier: self.tier.clone(),
            quota_bytes: entitlement::quota(self.quota_bytes),
            status: self.status.clone(),
            period_until: self.period_until.map(entitlement::day),
        }
    }

    /// The drive as a row to write from: its entitlement, version and MAC as loaded. A write
    /// from it applies only while the row is still at that version.
    pub fn row(&self) -> rowsig::DriveRow {
        rowsig::DriveRow {
            fields: self.fields(),
            version: self.version,
            mac: self.mac.clone(),
        }
    }
}

pub async fn load_drive<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<Drive, Response> {
    find_drive(svc, id)
        .await?
        .ok_or_else(|| Response::error(404, "no_such_drive", "unknown drive"))
}

/// [`load_drive`] where a drive that is not there is `None` and not an error: the caller that
/// walks a list (the pool's slots) passes over a drive that is gone and stops at one that does not
/// read or at a database that does not answer.
pub(crate) async fn find_drive<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
) -> Result<Option<Drive>, Response> {
    // the drive in its own database (A3, ARCH29 9.12.2); the bucket's block and the rollout's knob (WO-1: whether a drive row must carry its MAC) follow in one control request
    let r = svc
        .dbs
        .accounts
        .query("select d.* from drives d where d.id = ?", args![id])
        .await
        .map_err(db_err)?;
    let Some(row) = r.first() else {
        return Ok(None);
    };
    // the bucket is the drive's by name (`d_<x>` -> `d-<x>`, the only naming the token server
    // uses): a row a Turso writer pointed at another drive's bucket opens nothing (RCONTROL17 RC5)
    let bucket = row.text("bucket").map_err(row_err)?;
    if azlin_proto::control::drive_bucket(id).as_deref() != Some(bucket.as_str()) {
        crate::log_err(&format!(
            "drive {id}: its row names bucket {bucket:?}, not its own; refused"
        ));
        let why = "the drive's record is inconsistent";
        return Err(Response::error(500, "internal", why));
    }
    // the entitlement (tier, quota, status, period) is read only as its MAC vouches for it (WO-1,
    // RC5): a row a control-database writer changed is refused, never read as what it says. The
    // row's version and MAC are the ones that check read (`DriveRow::of`: a row from before the
    // columns is version 0 with no MAC), as the share peer's loader takes them - never read a
    // second time here by another rule
    let facts = entitlement::ctl_facts(svc, &bucket).await?;
    let entitled = entitlement::verified(svc, &row, facts.knob, id)?;
    // gone is what the pool's retirement made the drive - its status `retired`, as the MAC vouches for it - and never what
    // the unsigned `deleted_at` says: a writer set it to hide a lapsed, signed drive from every reader and from the tick
    // (X-DELTA-SCHEMA-MONEY2-2)
    if entitled.fields.status == "retired" {
        return Ok(None);
    }
    // the columns the schema says are not null are read as what they are: a drive whose status or
    // quota does not read is an error, never an empty status or a quota of 0 (REVIEW28 X-AR3-N7)
    Ok(Some(Drive {
        id: row.text("id").map_err(row_err)?,
        bucket,
        // the bucket row's block (AZLINSEC17 F30): `bucket move` switches that one; null without
        // a bucket row (a left join), then the drive's own
        block_id: match facts.block_id {
            Some(block) => block,
            None => row.int("block_id").map_err(row_err)?,
        },
        tier: row.text("tier").map_err(row_err)?,
        quota_bytes: row.int("quota_bytes").map_err(row_err)?,
        status: row.text("status").map_err(row_err)?,
        recovery_pubkey: row.opt_str("recovery_pubkey"),
        recovery_mac: row.opt_str("recovery_mac"),
        period_until: row.opt_i64("period_until"),
        lockdown_pending_until: row.opt_i64("lockdown_pending_until"),
        ban: crate::ban::ban_of(&row, id, &svc.config().masters()),
        version: entitled.version,
        mac: entitled.mac,
    }))
}

/// Changes a bucket row, signed by the current generation (AZLINSEC17 fix 5): nodes refuse a
/// bucket row no generation signed, and a row that nobody of ours signed is not signed now either
/// ([`rowsig::Signer`]). A change sets or lifts only its own read-only hold (K1-1).
pub(crate) async fn change_bucket<H: HttpPost>(
    svc: &Service<H>,
    name: &str,
    now: UnixSecs<WorkerClock>,
    change: impl Fn(&mut Bucket, &mut Holds),
) -> Result<(), Response> {
    let now = now.get();
    let keys = svc.signer(UnixSecs::new(now)).await?;
    rowsig::update_bucket(&svc.dbs.ctl, keys.signer(), name, change)
        .await
        .map_err(db_err)?;
    Ok(())
}

/// [`change_bucket`] in one transaction with `with`, its statements and checks first (RF5,
/// [`rowsig::update_bucket_with`]): the bucket changes only together with them, and only while
/// every check holds - [`rowsig::BucketWrite::Refused`] otherwise, nothing written.
pub(crate) async fn change_bucket_with<H: HttpPost>(
    svc: &Service<H>,
    name: &str,
    now: UnixSecs<WorkerClock>,
    with: &Tx,
    change: impl Fn(&mut Bucket, &mut Holds),
) -> Result<rowsig::BucketWrite, Response> {
    let now = now.get();
    let keys = svc.signer(UnixSecs::new(now)).await?;
    rowsig::update_bucket_with(&svc.dbs.ctl, keys.signer(), name, with, change)
        .await
        .map_err(db_err)
}

/// Why a long-lived key's insert is refused when its block got a new box key after the key was
/// sealed (a `block rekey`).
pub(crate) const KEY_RESEALED: &str = "the block's box key changed meanwhile";

/// The insert of the long-lived key `fields` (signed `sig`), sealed to `box_pubkey` of block
/// `block_id`, as a transaction (RF5): it holds only while the block's box key is still that one
/// (ARCH27 K2-10). A `block rekey` that came after the read re-seals every key it finds; one
/// inserted after its read but sealed to the old key would open with the key a fenced node holds.
fn sealed_key_insert(
    fields: &AccessKeyFields<'_>,
    sig: &str,
    block_id: i64,
    box_pubkey: &str,
) -> Tx {
    let mut tx = Tx::new();
    tx.push(azlin_proto::stmts::access_key(fields, Some(sig)))
        .check(
            Check::Exists(
                "select 1 from blocks where id = ? and box_pubkey = ?".into(),
                args![block_id, box_pubkey],
            ),
            KEY_RESEALED,
        );
    tx
}

/// A `revocations` row for `drive` (and `member`), signed (AZLINSEC17 fix 5), of a request that
/// began at `at`, on the clock of whoever writes it: the Worker's for the token server's own
/// requests, the control database's for `azctl drives ban` (through [`crate::ban::ban_drive`]).
/// The clock is a type parameter because an operator's second typed as the Worker's was the one
/// thing here that said a clock it was not (EDGE2-1). Its `not_before` leads the request by
/// [`creds::REVOCATION_LEAD_SECS`] (X-DELTA-EDGE-1): a refresh that began after this request did
/// and rotated its family before this request's transaction committed minted credentials issued
/// at its own, later second, and a row stamped with this request's start second covered none of
/// them. What a request hands out itself after such a row is issued at [`after_revocation`].
pub(crate) fn revocation<C: azlin_proto::units::Clock>(
    master: &MasterKey,
    drive: &str,
    member: Option<String>,
    at: UnixSecs<C>,
) -> Stmt {
    let r = creds::revocation_at(drive, member.as_deref(), at);
    rowsig::revocation_insert(master, &r)
}

/// The second the credentials a request hands out itself after the revocation it wrote at `at`
/// are issued at: past that row's `not_before`, which they must not be cut off by
/// ([`creds::issued_after_revocation`]).
fn after_revocation(at: UnixSecs<WorkerClock>) -> i64 {
    creds::issued_after_revocation(at).get()
}

/// `node_status` as the token server reads it: with the control database's clock beside every
/// heartbeat ([`azlin_proto::control::DB_NOW_SQL`]), so how long ago a node was heard is judged on
/// one clock (ARCH27 K8-5), never a node's stamp against a Worker's.
fn node_status_sql() -> String {
    format!(
        "select node_id, release, ready, disk_used, disk_total, reported_at, received_at, {} as db_now from node_status",
        azlin_proto::control::DB_NOW_SQL
    )
}

/// Whether the node of this `node_status` row was heard from recently enough for what it says to
/// count: within the pager's own bound ([`azlin_proto::paging::HEARTBEAT_DOWN_SECS`]), so "is this
/// node up" has one answer. A stamp from the future is no sign of life ([`Heard::within`]).
fn heard_recently(r: &azlin_proto::hrana::Row<'_>) -> bool {
    azlin_proto::control::Heard::new(
        r.i64("db_now"),
        r.opt_i64("received_at"),
        r.opt_i64("reported_at"),
    )
    .within(azlin_proto::paging::HEARTBEAT_DOWN_SECS)
}

/// Picks the block for a new bucket: the emptiest block below 85 % of its fill target (§7.3),
/// local first. Only the nodes heard from within the heartbeat bound count: a block none of
/// whose nodes reported (it never did, or it went quiet) takes no new drive - it used to read
/// fill 0.0 and win - and a node's disk is taken as its report gives it, never more used than
/// total and never negative (REVIEW28 X-AR2-A1; the rows are unsigned and any node token may
/// write them, which the schema batch's signed report ends).
pub async fn pick_block<H: HttpPost>(svc: &Service<H>) -> Result<(i64, String), Response> {
    let blocks = svc
        .dbs
        .ctl
        .query(
            "select id, endpoint, backend from blocks order by id",
            vec![],
        )
        .await
        .map_err(db_err)?;
    let stats = svc
        .dbs
        .ctl
        .query(&node_status_sql(), vec![])
        .await
        .map_err(db_err)?;
    let nodes = svc
        .dbs
        .ctl
        .query("select id, block_id from nodes", vec![])
        .await
        .map_err(db_err)?;
    let mut best: Option<(f64, i64, String)> = None;
    for b in blocks.iter() {
        let id = b.i64("id");
        let (mut used, mut total, mut heard) = (0i64, 0i64, 0usize);
        for n in nodes.iter().filter(|n| n.i64("block_id") == id) {
            let Some(s) = stats.iter().find(|s| s.i64("node_id") == n.i64("id")) else {
                continue;
            };
            if !heard_recently(&s) {
                continue;
            }
            let node_total = s.i64("disk_total").max(0);
            used = used.saturating_add(s.i64("disk_used").clamp(0, node_total));
            total = total.saturating_add(node_total);
            heard += 1;
        }
        // nobody heard, or nobody with a disk: no fill to compare, no new drive
        if heard == 0 || total <= 0 {
            continue;
        }
        let fill = used as f64 / total as f64 / azlin_proto::control::FILL_TARGET;
        if fill >= azlin_proto::control::CAPACITY_STOP_PLACING {
            continue;
        }
        let penalty = if b.str("backend") == "local" {
            0.0
        } else {
            1.0
        };
        let score = fill + penalty;
        if best.as_ref().map(|(s, _, _)| score < *s).unwrap_or(true) {
            best = Some((score, id, b.str("endpoint")));
        }
    }
    best.map(|(_, id, e)| (id, e)).ok_or_else(|| {
        Response::error(
            503,
            "no_capacity",
            "no block can take a new drive right now",
        )
    })
}

/// The random bytes of a drive token, before its tag.
const TOKEN_NONCE: usize = 12;
/// The length of a drive token's tag ([`rowsig::token_tag`]).
const TOKEN_TAG: usize = 16;

/// A drive token of `family` at `generation`: `dt_<family>.<generation>.<nonce><tag>`, the tag
/// `master`'s over the three ([`rowsig::token_tag`]), so a token newer than its family's row is
/// still known as ours ([`tagged_generation`]).
pub(crate) fn new_token(master: &MasterKey, family: &str, generation: i64) -> String {
    let mut tail = azlin_proto::random_vec(TOKEN_NONCE);
    let tag = rowsig::token_tag(master, family, generation, &tail);
    tail.extend_from_slice(&tag);
    format!("dt_{family}.{generation}.{}", azlin_proto::b64url(&tail))
}

/// The family and the generation of `token` when one of `masters` tagged it; none for a token
/// without a tag (made before the tags), another form, or a tag that does not check.
pub(crate) fn tagged_generation(masters: &[MasterKey], token: &str) -> Option<(String, i64)> {
    let mut parts = token.strip_prefix("dt_")?.splitn(3, '.');
    let family = parts.next()?;
    let generation: i64 = parts.next()?.parse().ok()?;
    let tail = azlin_proto::b64url_decode(parts.next()?)?;
    if tail.len() != TOKEN_NONCE + TOKEN_TAG {
        return None;
    }
    let (nonce, tag) = tail.split_at(TOKEN_NONCE);
    rowsig::token_tag_ok(masters, family, generation, nonce, tag)
        .then(|| (family.to_string(), generation))
}

/// A token family for `member`, not written yet: its first token, its id and the statements that
/// make it (the family, MAC'd by `master`, and the drive's member).
pub(crate) struct PlannedFamily {
    pub token: azlin_proto::Secret<String>,
    pub family: String,
    pub stmts: Vec<Stmt>,
}

/// Plans a token family for `member` of `drive` ([`PlannedFamily`]).
pub(crate) fn plan_family(
    master: &MasterKey,
    drive: &str,
    member: &str,
    now: i64,
) -> PlannedFamily {
    let family = azlin_proto::random_id("f_");
    let token = new_token(master, &family, 0);
    // a day's start only (D37): a family's times never line up with anything to the second
    let day = azlin_proto::time::day_start(now);
    let row = FamilyRow {
        family: family.clone(),
        drive: drive.to_string(),
        member: member.to_string(),
        current_hash: token_hash(&token),
        generation: 0,
        used_hashes: String::new(),
        created_at: day,
        last_used_at: Some(day),
        revoked_at: None,
        current_used: false,
    };
    let stmts = vec![
        azlin_proto::private::rows::family_insert(master, &row),
        // a member removed before and added again is live again
        Stmt::new("insert into drive_members(drive, member, role, added_at) values(?,?,'member',?) on conflict(drive, member) do update set removed_at = null", args![drive, member, day]),
    ];
    PlannedFamily {
        token: token.into(),
        family,
        stmts,
    }
}

/// Creates a token family for `member` and returns the first token.
pub async fn new_family<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    member: &str,
    now: i64,
) -> Result<String, Response> {
    // MAC'd by the current master (AZLINSEC17 F25): a family a Turso writer adds opens nothing
    let master = svc.current_master().await?;
    let planned = plan_family(&master, drive, member, now);
    svc.dbs
        .accounts
        .execute_many(&planned.stmts)
        .await
        .map_err(db_err)?;
    Ok(planned.token.expose_owned())
}

/// Resolves a bearer drive token: `(family, member)`; a reused old token revokes the family (§4.9).
pub async fn authenticate<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    req: &Request,
    now: i64,
) -> Result<(String, String), Response> {
    let caller = authenticate_as(svc, drive, req, now, Use::Grant).await?;
    Ok((caller.family, caller.member))
}

/// [`authenticate`] for the calls that only read or add (the drive's info, a restore's status,
/// diagnostics, redeeming period tokens and vouchers): the token the family rotated from last
/// counts too, so a refresh running at the same moment does not make the other call a "reuse"
/// that revokes the family. The refresh and every call that grants (members, keys, the recovery
/// key, lockdowns, restores) keep the strict check; an older token is a reuse everywhere.
pub async fn authenticate_read<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    req: &Request,
    now: i64,
) -> Result<(String, String), Response> {
    let caller = authenticate_as(svc, drive, req, now, Use::Read).await?;
    Ok((caller.family, caller.member))
}

/// What a call does with the token it presents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Spends it for the next one.
    Refresh,
    /// Grants something with it (members, keys, lockdowns, restores): a device does, a bridge does not.
    Grant,
    /// Takes a member out: a device another one, a bridge itself.
    TakeOut,
    /// Reads or adds: the token rotated from last counts too.
    Read,
}

/// Which of the family's tokens a caller presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presented {
    Current,
    /// The token rotated from last while the current one was never presented: the answer of
    /// that rotation was lost, the caller still holds this one.
    LostAnswer,
    /// The token rotated from last after the current one was used: a read racing a refresh.
    Previous,
}

/// A caller whose drive token checked out, and the family row as it was then.
pub(crate) struct Caller {
    pub family: String,
    pub member: String,
    seen: VerifiedFamily,
    presented: Presented,
}

async fn authenticate_as<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    req: &Request,
    now: i64,
    usage: Use,
) -> Result<Caller, Response> {
    let token = req
        .bearer()
        .ok_or_else(|| Response::error(401, "unauthorized", "a drive token is required"))?;
    let family = token
        .strip_prefix("dt_")
        .and_then(|t| t.split('.').next())
        .ok_or_else(|| Response::error(401, "unauthorized", "malformed drive token"))?;
    let r = svc
        .dbs
        .accounts
        .query(
            "select * from drive_tokens where family = ? and drive = ?",
            args![family, drive],
        )
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| Response::error(401, "unauthorized", "unknown token"))?;
    if row.opt_i64("revoked_at").is_some() {
        return Err(Response::error(
            401,
            "credentials_revoked",
            "this device was removed from the drive",
        ));
    }
    // a family nobody ever held opens nothing after its join deadline, on a paid drive too (X-DELTA-KEYS5-5)
    if never_held_past_deadline(&rowsig::row_family(&row), UnixSecs::new(now)) {
        return Err(Response::error(
            401,
            "credentials_revoked",
            "this device was not opened within the days its code was good for: add it again from a device of the drive",
        ));
    }
    if row.i64("last_used_at") + FAMILY_IDLE_SECS.to_i64() < now
        && !paid_or_in_grace(svc, drive, now).await?
    {
        return Err(Response::error(
            401,
            "credentials_revoked",
            "token family expired after 90 days unused",
        ));
    }
    // only a family a token master MAC'd counts (AZLINSEC17 F25): not one a Turso writer planted,
    // pointed at another drive or member, gave its own token hash or took the revocation off
    let mac = row.opt_str("mac");
    // by a generation that is not retired (RCONTROL17 RC3)
    let masters = svc.verifying_masters(now).await?;
    let Some(seen) = VerifiedFamily::check(&masters, rowsig::row_family(&row), mac.as_deref())
    else {
        return Err(unverified("token", mac.is_none()));
    };
    let h = token_hash(token);
    // constant time, as the claim ticket's (RCONTROL17 RC23)
    let same = |a: &str| azlin_proto::ct_eq(a.as_bytes(), h.as_bytes());
    let f = seen.row();
    let rotated_from_last = f.used_hashes.rsplit(',').next().is_some_and(same);
    let presented = if same(&f.current_hash) {
        Some(Presented::Current)
    } else if rotated_from_last && !f.current_used {
        Some(Presented::LostAnswer)
    } else if rotated_from_last && usage == Use::Read {
        Some(Presented::Previous)
    } else {
        None
    };
    if let Some(presented) = presented {
        bridge_may(svc, drive, &f.member, usage).await?;
        // the current token's first use closes the lost-answer grace of the one before it (a
        // refresh rotates it away anyway)
        if presented == Presented::Current && !f.current_used && usage != Use::Refresh {
            let master = svc.current_master().await?;
            let mark = azlin_proto::private::rows::family_mark_used(&master, &seen);
            svc.dbs
                .accounts
                .execute(&mark.sql, mark.args)
                .await
                .map_err(db_err)?;
        }
        return Ok(Caller {
            family: family.to_string(),
            member: f.member.clone(),
            seen,
            presented,
        });
    }
    if f.used_hashes.split(',').any(same) {
        // Reuse of a rotated token: it leaked. Revoke the whole family and cut the nodes off. The
        // revocation WITH the MAC of its revoked state, the signed revocation the nodes act on and
        // the log line are ONE transaction (X-COORD-5): the MAC was a call after the commit, and a
        // failure or a cut invocation there left a revoked row that still verifies as the unrevoked
        // one it was - a control-database writer who clears `revoked_at` brought the leaked family
        // back. A family rotated after this read refuses the transaction and it is planned again.
        let master = svc.current_master().await?;
        let member = row.str("member");
        for _ in 0..rowsig::CAS_TRIES {
            let mut with = Tx::new();
            revoke_families_in(
                svc,
                &master,
                "family = ?",
                args![family],
                now,
                "reuse",
                &mut with,
                FAMILIES_CHANGED,
            )
            .await?;
            with.extend([
                revocation(
                    &master,
                    drive,
                    Some(member.clone()),
                    UnixSecs::<WorkerClock>::new(now),
                ),
                azlin_proto::private::stmts::lockdown_log(
                    drive,
                    now,
                    "token_reuse",
                    &member,
                    Some(family),
                ),
            ]);
            match svc.dbs.accounts.commit(&with).await {
                Ok(_) => {
                    return Err(Response::error(
                        401,
                        "token_reuse",
                        "an old token was reused: the device must sign in again",
                    ))
                }
                Err(TxError::Refused(why)) if why == FAMILIES_CHANGED => continue,
                Err(e) => return Err(crate::tx_err(e)),
            }
        }
        return Err(Response::error(
            503,
            "try_again",
            "the family changed under its revocation; the token is refused until it is revoked, try again",
        ));
    }
    // A token newer than its family's row that a token master tagged: the row is behind, not the
    // token (the control database restored from an older export, DOCS27 #5). The family is
    // re-anchored on it and the row's token counted as rotated away, so the device goes on and a
    // later use of anything older is a reuse as before. A token without a tag (made before the
    // tags) or with a forged one stays unknown.
    if let Some((_, generation)) =
        tagged_generation(&masters, token).filter(|(fam, g)| *fam == f.family && *g > f.generation)
    {
        bridge_may(svc, drive, &f.member, usage).await?;
        return reanchor(svc, drive, &seen, &h, generation, now).await;
    }
    Err(Response::error(401, "unauthorized", "unknown token"))
}

/// Whether `member` may do `usage`, when it is a bridge: it reads and writes the files of its drive and can leave it.
/// Whoever else opens the drive is decided on the device it belongs to.
async fn bridge_may<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    member: &str,
    usage: Use,
) -> Result<(), Response> {
    let MemberName::BridgeOf(device) = MemberName::of(member) else {
        return Ok(());
    };
    device_is_here(svc, drive, device).await?;
    match usage {
        Use::Grant => Err(bridge_changes_none()),
        Use::Refresh | Use::TakeOut | Use::Read => Ok(()),
    }
}

fn bridge_changes_none() -> Response {
    let why = "a bridge changes nothing about who opens the drive: do it on the computer it belongs to";
    Response::error(403, "bridge_changes_none", why)
}

/// Whether `device`, whose bridge asks, is a device of `drive`: a bridge opens nothing without it, however its device went (a
/// removal takes both out at once, a leaked token of the device revokes only the device's).
async fn device_is_here<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    device: &str,
) -> Result<(), Response> {
    let sql = "select 1 from drive_members m join drive_tokens t on t.drive = m.drive and t.member = m.member where m.drive = ? and m.member = ? and m.removed_at is null and t.revoked_at is null limit 1";
    let here = svc
        .dbs
        .accounts
        .query(sql, args![drive, device])
        .await
        .map_err(db_err)?;
    if here.is_empty() {
        let why = "the device of this bridge was removed from the drive";
        return Err(Response::error(401, "credentials_revoked", why));
    }
    Ok(())
}

/// Moves the family `seen` of `drive` on to the presented token (hash `h`, `generation`) and
/// returns its caller: a compare-and-swap on the row as it was seen, with a line in the drive's
/// log.
async fn reanchor<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    seen: &VerifiedFamily,
    h: &str,
    generation: i64,
    now: i64,
) -> Result<Caller, Response> {
    let f = seen.row();
    let mut used: Vec<String> = f
        .used_hashes
        .split(',')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    used.push(f.current_hash.clone());
    while used.len() > USED_HASHES_KEPT {
        used.remove(0);
    }
    let new = FamilyRow {
        current_hash: h.to_string(),
        generation,
        used_hashes: used.join(","),
        last_used_at: Some(azlin_proto::time::day_start(now)),
        current_used: true,
        ..f.clone()
    };
    let master = svc.current_master().await?;
    let detail = format!(
        "a token of generation {generation} came while the row knew {}: the control database was behind it (restored); the family goes on from it",
        f.generation
    );
    let rows = svc
        .dbs.accounts
        .transaction(&[
            azlin_proto::private::rows::family_rotate(&master, seen, &new),
            Stmt::new(
                "insert into lockdown_log(drive, at, action, authorized_by, detail) select ?, ?, ?, ?, ? where changes() = 1",
                args![drive, now, "token_reanchored", f.member.as_str(), detail],
            ),
        ])
        .await
        .map_err(db_err)?;
    if rows.first().map_or(0, |r| r.affected_rows) != 1 {
        return Err(changed_meanwhile());
    }
    let mac = rowsig::row_mac(&master, &rowsig::family_msg(&new));
    let member = new.member.clone();
    let seen =
        VerifiedFamily::check(std::slice::from_ref(&master), new, Some(&mac)).ok_or_else(|| {
            Response::error(500, "internal", "the re-anchored family does not verify")
        })?;
    Ok(Caller {
        family: seen.row().family.clone(),
        member,
        seen,
        presented: Presented::Current,
    })
}

/// Whether the drive is paid at `now`, or unpaid within its read-only grace, or locked: its
/// families do not run out idle then, so a device opened twice a year still reaches the months
/// it paid for, and the owner of a locked drive who comes back after years can still prove it
/// and pay to get it back.
async fn paid_or_in_grace<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    now: i64,
) -> Result<bool, Response> {
    // the entitlement as its MAC vouches for it (WO-1): a far `period_until` a writer set keeps no
    // family from running out idle, and a drive whose record does not verify is not paid
    let entitlement::Checked::Verified(read) =
        entitlement::check(svc, drive, entitlement::day(now)).await?
    else {
        return Ok(false);
    };
    let f = &read.row.fields;
    if crate::archive::is_locked(&f.status) {
        return Ok(true);
    }
    let until = f.period_until.map(|t| t.get());
    Ok(until.is_some_and(|p| now <= p + READ_ONLY_GRACE_SECS.to_i64()))
}

/// When a family last used at the day `last_used` stops opening anything, its drive paid until
/// `period_until` (the idle limit does not run while the drive is paid or in its grace).
pub fn family_expires_at(last_used: i64, period_until: Option<i64>) -> i64 {
    let idle = last_used + FAMILY_IDLE_SECS.to_i64();
    period_until.map_or(idle, |p| idle.max(p + READ_ONLY_GRACE_SECS.to_i64()))
}

/// Whether a family of `member` is one the server makes for a first use that waits on something other than a device's
/// join: the owner's ([`OWNER_MEMBER`]), a pick-up's ([`PICKUP_PREFIX`]: its token is in the answer that made it) and a
/// recovery lockdown's pending one ([`RECOVERY_PENDING`]: it waits for the 48 h notice). The join deadline is none of
/// theirs: a pool drive's owner family waits in the pool for its signup and a sealed signup's for the buyer's app.
fn made_by_the_server(member: &str) -> bool {
    member == OWNER_MEMBER || member == RECOVERY_PENDING || member.starts_with(PICKUP_PREFIX)
}

/// Whether `member` is who a drive was sold to: its owner, or one of the pick-ups of its sign-up.
#[must_use]
pub fn bought_it(member: &str) -> bool {
    member == OWNER_MEMBER || member.starts_with(PICKUP_PREFIX)
}

/// Whether `family` is one nobody ever held and its join deadline ([`JOIN_DEADLINE_SECS`]) has passed at `now`: its first
/// token was never presented (`generation` 0 and `current_used` false - a row from before the flag counts as used,
/// [`rowsig::row_family`]), it is a joining device's ([`made_by_the_server`] is not) and it was made more than the deadline
/// ago (`created_at`, a day's start). The token is refused on use and the tick deletes the family ([`join_deadline_sql`],
/// this rule's twin on SQL), the family and nothing else.
pub(crate) fn never_held_past_deadline(family: &FamilyRow, now: UnixSecs<WorkerClock>) -> bool {
    family.generation == 0
        && !family.current_used
        && !made_by_the_server(&family.member)
        && family.created_at + JOIN_DEADLINE_SECS.to_i64() < now.get()
}

/// The tick's twin of [`never_held_past_deadline`]: deletes the live families nobody ever held that were made before the
/// day its one argument names (`now` less [`JOIN_DEADLINE_SECS`]), by the same members and the same columns.
pub(crate) fn join_deadline_sql() -> String {
    format!(
        "delete from drive_tokens where revoked_at is null and generation = 0 and current_used = 0 and member != '{OWNER_MEMBER}' and member != '{RECOVERY_PENDING}' and member not like '{PICKUP_PREFIX}%' and created_at < ?"
    )
}

/// A 503 of a refresh before its rotation names that nothing was spent: the client sends the
/// same token again.
fn not_spent(mut r: Response) -> Response {
    if r.status != 503 {
        return r;
    }
    if let Ok(mut body) = serde_json::from_slice::<J>(&r.body) {
        body["spent"] = json!(false);
        r.body = serde_json::to_vec(&body).unwrap_or_default();
    }
    r
}

/// A drive token the rotation made. It exists only here and in the answer, so nothing that can
/// fail may run between the rotation and [`RotatedToken::into_answer`].
#[must_use = "the new token exists only in the answer"]
pub(crate) struct RotatedToken(String);

impl RotatedToken {
    /// The answer `body` (a credentials bundle) with the new token.
    pub(crate) fn into_answer(self, body: J) -> Response {
        self.into_response(200, body)
    }

    /// The answer `body` with the new token, as `status`.
    pub(crate) fn into_response(self, status: u16, mut body: J) -> Response {
        body["drive_token"] = json!(self.0);
        Response::json(status, body)
    }
}

/// Rotates the caller's family: the old hash moves to `used_hashes`. After a lost answer the
/// lost token is spent instead and the caller's stays the one rotated from last, so it may ask
/// again until the new one is used. A compare-and-swap on the row the caller's check saw.
async fn rotate<H: HttpPost>(
    svc: &Service<H>,
    caller: &Caller,
    now: i64,
) -> Result<RotatedToken, Response> {
    let (update, token, _) = rotation(svc, caller, now).await?;
    // an error here may come after the write landed: the answer says nothing about the token,
    // and the same token asks again (a lost answer)
    let changed = svc
        .dbs
        .accounts
        .execute(&update.sql, update.args)
        .await
        .map_err(db_err)?;
    if changed == 0 {
        return Err(changed_meanwhile());
    }
    Ok(RotatedToken(token))
}

/// The rotation of the caller's family ([`rotate`]): its compare-and-swap, the new token and
/// its generation.
async fn rotation<H: HttpPost>(
    svc: &Service<H>,
    caller: &Caller,
    now: i64,
) -> Result<(Stmt, String, i64), Response> {
    let old = caller.seen.row();
    let gen = old.generation + 1;
    let master = svc.current_master().await.map_err(not_spent)?;
    let token = new_token(&master, &old.family, gen);
    let mut used: Vec<String> = old
        .used_hashes
        .split(',')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    if caller.presented == Presented::LostAnswer {
        let held = used.pop();
        used.push(old.current_hash.clone());
        used.extend(held);
    } else {
        used.push(old.current_hash.clone());
    }
    while used.len() > USED_HASHES_KEPT {
        used.remove(0);
    }
    // the day of the last use only (D37: a drive's first refresh follows its payment closely)
    let day = azlin_proto::time::day_start(now);
    let new = FamilyRow {
        current_hash: token_hash(&token),
        generation: gen,
        used_hashes: used.join(","),
        last_used_at: Some(day),
        current_used: false,
        ..old.clone()
    };
    // MAC'd again (AZLINSEC17 F25)
    Ok((
        azlin_proto::private::rows::family_rotate(&master, &caller.seen, &new),
        token,
        gen,
    ))
}

/// The family changed between the caller's check and its rotation: nothing was spent.
fn changed_meanwhile() -> Response {
    not_spent(Response::error(
        503,
        "try_again",
        "the token changed meanwhile; try again",
    ))
}

/// The family `family` of `drive` that a grant made at `generation`, for its request asked
/// again: its token was lost on the way, so the family is rotated once more
/// ([`grant_again`]). Refused when the family is gone or revoked, or when its token was used
/// or refreshed meanwhile - then the answer did arrive ([`idempotent::already_answered`]).
async fn fresh_grant<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    family: &str,
    generation: i64,
    now: i64,
) -> Result<Caller, Response> {
    let sql = "select * from drive_tokens where drive = ? and family = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![drive, family])
        .await
        .map_err(db_err)?;
    let gone = || {
        let why = "the grant of this request was revoked";
        Response::error(401, "credentials_revoked", why)
    };
    let row = rows.first().ok_or_else(gone)?;
    if row.opt_i64("revoked_at").is_some() {
        return Err(gone());
    }
    let mac = row.opt_str("mac");
    let masters = svc.verifying_masters(now).await?;
    let Some(seen) = VerifiedFamily::check(&masters, rowsig::row_family(&row), mac.as_deref())
    else {
        return Err(unverified("token", mac.is_none()));
    };
    if seen.row().current_used || seen.row().generation != generation {
        return Err(idempotent::already_answered());
    }
    Ok(Caller {
        family: family.to_string(),
        member: seen.row().member.clone(),
        seen,
        presented: Presented::Current,
    })
}

/// The grant `caller` (checked by [`fresh_grant`]) rotated once more for its request asked
/// again, the kept answer moved to the new generation in the same transaction - so the next
/// repeat is answered too, and a refresh in between is not. `body` with the new token, as
/// `status`.
async fn grant_again<H: HttpPost>(
    svc: &Service<H>,
    once: &Once,
    caller: &Caller,
    kept_body: J,
    status: u16,
    answer: J,
    now: i64,
) -> ApiResult {
    let (update, token, generation) = rotation(svc, caller, now).await?;
    let kept = Kept::Family {
        family: caller.family.clone(),
        generation,
        status,
        body: kept_body,
    };
    let moved = once.kept_again(svc, &kept).await?;
    let rows = svc
        .dbs
        .accounts
        .transaction(&[update, moved])
        .await
        .map_err(db_err)?;
    if rows.first().map_or(0, |r| r.affected_rows) == 0 {
        return Err(changed_meanwhile());
    }
    Ok(RotatedToken(token).into_response(status, answer))
}

/// A grant's kept answer for its request `once` asked again: an answer without a token as it
/// was, one with a token family as that family rotated once more ([`grant_again`]).
pub(crate) async fn answer_again<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    once: &Once,
    kept: Kept,
    now: i64,
) -> ApiResult {
    match kept {
        Kept::Answer { status, body } | Kept::Request { status, body, .. } => {
            Ok(Response::json(status, body))
        }
        Kept::Family {
            family,
            generation,
            status,
            body,
        } => {
            let caller = fresh_grant(svc, drive, &family, generation, now).await?;
            grant_again(svc, once, &caller, body.clone(), status, body, now).await
        }
    }
}

/// A new drive's grant (a voucher's sign-up) asked again: its kept answer names the drive and
/// its first family, which is rotated once more ([`fresh_grant`]: refused when that token was
/// used, so the first answer did arrive). The drive's claim ticket is derived from the token the
/// answer carries, so the drive gets the new token's ticket while nobody picked it up yet; the
/// rotation, the ticket and the kept answer's new generation go in one transaction. The sign-up
/// is built anew around the new token (`status`, as the first answer was).
pub(crate) async fn signup_again<H: HttpPost>(
    svc: &Service<H>,
    once: &Once,
    kept: Kept,
    now: i64,
) -> ApiResult {
    let Kept::Family {
        family,
        generation,
        status,
        body,
    } = kept
    else {
        return Err(Response::error(
            500,
            "internal",
            "a sign-up's kept answer holds no family",
        ));
    };
    let drive_id = body["drive"].as_str().unwrap_or_default().to_string();
    let caller = fresh_grant(svc, &drive_id, &family, generation, now).await?;
    let (update, token, generation) = rotation(svc, &caller, now).await?;
    let kept = Kept::Family {
        family: caller.family.clone(),
        generation,
        status,
        body,
    };
    let moved = once.kept_again(svc, &kept).await?;
    let master = svc.current_master().await?;
    let ticket_hash = token_hash(&pool::claim_ticket(&token));
    let claim_mac = rowsig::row_mac(&master, &rowsig::claim_msg(&drive_id, &ticket_hash));
    let ticket = Stmt::new(
        "update drive_claims set ticket_hash = ?, mac = ? where drive = ? and claims = 0",
        args![ticket_hash, claim_mac, drive_id.clone()],
    );
    let rows = svc
        .dbs
        .accounts
        .transaction(&[update, moved, ticket])
        .await
        .map_err(db_err)?;
    if rows.first().map_or(0, |r| r.affected_rows) == 0 {
        return Err(changed_meanwhile());
    }
    let drive = load_drive(svc, &drive_id).await?;
    let first = pool::first_credentials_at(now);
    let mut signup =
        signup_response(svc, &drive, "Azlin Storage", OWNER_MEMBER, &token, first).await?;
    signup["claim"] = pool::claim_fields(&token);
    Ok(Response::json(status, signup))
}

/// The family a drive token names (`dt_<family>.<generation>.<random>`).
pub(crate) fn family_in(token: &str) -> Option<&str> {
    token.strip_prefix("dt_").and_then(|t| t.split('.').next())
}

/// A token family or recovery key whose MAC does not verify (AZLINSEC17 F25). With a MAC: a
/// Turso writer's, refused. Without one: a writer's too, or a row from before the MACs that
/// `azctl` has not adopted yet (the first rollout after the upgrade does); the client tries again.
pub(crate) fn unverified(what: &str, missing: bool) -> Response {
    if missing {
        let message = format!("this {what} is not verified yet; try again later");
        return Response::error(503, "not_verified", message);
    }
    Response::error(401, "unauthorized", format!("unknown {what}"))
}

/// The drive's block as a master's holder wrote it (RCONTROL17 RC1): once generations exist only a
/// row one of the server's masters signed, so nothing is sealed to a box key a Turso writer chose.
/// 503 `not_verified` otherwise (logged: a writer's change, or a block `azctl` has not signed).
pub(crate) async fn verified_block<H: HttpPost>(
    svc: &Service<H>,
    block_id: i64,
    now: i64,
) -> Result<azlin_proto::control::Block, Response> {
    let found = svc
        .dbs
        .ctl
        .query("select * from blocks where id = ?", args![block_id])
        .await
        .map_err(db_err)?;
    let r = found
        .first()
        .ok_or_else(|| Response::error(500, "internal", "the drive's block is gone"))?;
    let b = rows::row_block(r);
    let signers = svc.signers(now).await?;
    if let Some(masters) = signers.as_deref() {
        if !rowsig::block_signed(masters, &b, &rows::row_sig(r)) {
            crate::log_err(&format!(
                "block {block_id}: its row carries no signature of a master this server holds"
            ));
            return Err(unverified("block", true));
        }
    }
    Ok(b)
}

/// A `node_config` value: none when the row is missing (or the table, before `schema apply`),
/// and once generations exist none unless a generation that counts signed it, so a Turso writer
/// cannot set a knob the server acts on.
pub async fn signed_config<H: HttpPost>(
    svc: &Service<H>,
    key: &str,
    signers: Option<&[MasterKey]>,
) -> Result<Option<String>, Response> {
    // a database without the table is behind the code (503), not one without the setting: the
    // TLS domains to order, the failover domain to name (REVIEW28 X-AR3-N6)
    let rows = svc
        .dbs
        .ctl
        .query(
            "select value, version, sig from node_config where key = ?",
            args![key],
        )
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let value = r.str("value");
    if let Some(masters) = signers {
        let sig = rows::row_sig(r);
        let msg = rowsig::config_msg(key, &value, sig.version);
        if !rowsig::signed_by_any(masters, &msg, sig.sig.as_deref()) {
            crate::log_err(&format!(
                "node_config {key} is not signed by a master this server holds: ignored"
            ));
            return Ok(None);
        }
    }
    Ok(Some(value))
}

/// The failover domain (D36, §7.12) the refresh names: node config `failover_domain`, signed by a
/// master this server holds once generations exist (a Turso writer cannot send clients to a domain
/// of its own); empty, missing or not a domain: off.
pub async fn failover_domain<H: HttpPost>(
    svc: &Service<H>,
    signers: Option<&[MasterKey]>,
) -> Result<Option<String>, Response> {
    let key = azlin_proto::control::FAILOVER_DOMAIN_KEY;
    let Some(value) = signed_config(svc, key, signers).await? else {
        return Ok(None);
    };
    let value = value.trim().trim_end_matches('.').to_ascii_lowercase();
    if value.is_empty() || !azlin_proto::control::valid_domain(&value) {
        return Ok(None);
    }
    Ok(Some(value))
}

/// The nodes of `block_id` in slot order: once generations exist, only rows a master this
/// server holds signed (AZLINSEC17 fix 5; a Turso writer cannot send clients elsewhere, nor
/// slip in a node key of its own).
pub async fn signed_nodes<H: HttpPost>(
    svc: &Service<H>,
    block_id: i64,
    signers: Option<&[MasterKey]>,
) -> Result<Vec<Node>, Response> {
    let found = svc
        .dbs
        .ctl
        .query(
            "select * from nodes where block_id = ? order by slot",
            args![block_id],
        )
        .await
        .map_err(db_err)?;
    let mut nodes: Vec<Node> = Vec::new();
    for r in found.iter() {
        let n = rows::row_node(r);
        let counts = match signers {
            Some(masters) => rowsig::node_signed(masters, &n, &rows::row_sig(r)),
            None => true,
        };
        if counts {
            nodes.push(n);
        }
    }
    Ok(nodes)
}

/// The node list for a drive, ordered by release (D53).
pub async fn node_list<H: HttpPost>(
    svc: &Service<H>,
    block_id: i64,
    canary: bool,
    now: i64,
) -> Result<(Vec<J>, Vec<String>), Response> {
    // clients go to these addresses
    let signers = svc.signers(now).await?;
    let nodes = signed_nodes(svc, block_id, signers.as_deref()).await?;
    // a node that stopped reporting is not ready, whatever its last report said, and gets no
    // address clients dial (REVIEW28 X-AR2-C2: a dead node stayed "ready" for ever)
    let statuses: Vec<NodeStatus> = svc
        .dbs
        .ctl
        .query(&node_status_sql(), vec![])
        .await
        .map_err(db_err)?
        .iter()
        .map(|r| NodeStatus {
            node_id: r.i64("node_id"),
            release: r.opt_str("release"),
            ready: r.bool("ready") && heard_recently(&r),
            reported_at: r.opt_i64("reported_at"),
            ..Default::default()
        })
        .collect();
    let ordered = ControlSnapshot::ordered_nodes(&nodes, &statuses, canary);
    let fdomain = failover_domain(svc, signers.as_deref()).await?;
    let failover_of = |n: &Node| {
        fdomain
            .as_deref()
            .and_then(|d| azlin_proto::control::failover_url(&n.public_url, &n.name, d))
    };
    let list: Vec<J> = ordered
        .iter()
        .map(|n| {
            let st = statuses.iter().find(|s| s.node_id == n.id);
            let host = n
                .public_url
                .split("://")
                .nth(1)
                .unwrap_or(&n.public_url)
                .split('/')
                .next()
                .unwrap_or("")
                .to_string();
            let ready = st.map(|s| s.ready).unwrap_or(false);
            // S3 over iroh: a ready node's public IPv4 and the fleet's fixed iroh UDP port, so a
            // client dials it directly (no relay, no address lookup)
            let iroh_addrs: Vec<String> = n
                .ipv4
                .as_deref()
                .filter(|ip| ready && ip.parse::<std::net::Ipv4Addr>().is_ok())
                .map(|ip| format!("{ip}:{}", azlin_proto::node_toml::DEFAULT_IROH_PORT))
                .into_iter()
                .collect();
            let mut entry = json!({
                "name": n.name,
                "url": n.public_url,
                "host": host,
                "ipv4": n.ipv4,
                "ipv6": n.ipv6,
                "release": st.and_then(|s| s.release.clone()),
                "ready": ready,
                // S3 over iroh: a node's iroh endpoint id is its Ed25519 identity, stored base64 as
                // sign_pubkey, written the way iroh writes ids (hex)
                "iroh_id": azlin_proto::b64_decode(&n.sign_pubkey).map(|k| azlin_proto::hex(&k)),
                "iroh_addrs": iroh_addrs,
            });
            // D36: the node's name on the failover domain, when it is on
            if let Some(u) = failover_of(n) {
                entry["failover_url"] = json!(u);
            }
            entry
        })
        .collect();
    // the primary names first, then the failover domain's (D36): a client that cannot resolve
    // the first ones tries the others
    let mut urls: Vec<String> = ordered.iter().map(|n| n.public_url.clone()).collect();
    urls.extend(ordered.iter().filter_map(|n| failover_of(n)));
    let _ = semver_key("0");
    Ok((list, urls))
}

/// Temporary credentials for a drive in the master's generation (the derivation nodes verify, §4.9).
pub fn issue_creds(
    master: &MasterKey,
    block_id: i64,
    drive: &Drive,
    member: &str,
    now: i64,
) -> creds::Credentials {
    // a banned drive reads only, during its grace (CONTRACT ban v1)
    let banned = drive.ban.as_ref().filter(|b| !b.locked(now));
    let perms = if drive.status == "read_only" || banned.is_some() {
        Perms::Ro
    } else {
        Perms::Rw
    };
    let mut p = creds::new_principal(
        block_id as u32,
        now,
        &drive.id,
        &drive.bucket,
        perms,
        None,
        Some(member.to_string()),
    );
    // and its credentials last an hour at most, never past the grace: a link presigned with them
    // dies with them
    if let Some(b) = banned {
        p.expires_at = p
            .expires_at
            .min(now + crate::ban::CRED_SECS.to_i64())
            .min(b.until);
    }
    master.issue(p)
}

/// The response AzDrive stores: `drive` for `drives.json`, `credentials` for the keyring (§10.1).
pub async fn signup_response<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    name: &str,
    member: &str,
    drive_token: &str,
    now: i64,
) -> Result<J, Response> {
    let (out, key) = signup_response_tx(svc, drive, name, member, drive_token, now).await?;
    // today's AzDrive (before C5): its long-lived key goes in before the answer goes out
    if !key.is_empty() {
        match svc.dbs.ctl.commit(&key).await {
            Ok(_) => {}
            Err(azlin_proto::hrana::TxError::Refused(_)) => {
                return Err(Response::error(503, "try_again", KEY_RESEALED))
            }
            Err(azlin_proto::hrana::TxError::Failed(e)) => return Err(db_err(e)),
        }
    }
    Ok(out)
}

/// [`signup_response`] with the long-lived key's insert planned and not run (`long_lived`, off in
/// every deployed environment): the key's transaction comes back beside the answer, empty when this
/// server hands out Azlin's own tokens, for a caller whose own transaction it joins
/// ([`Tx::merge`]). An approval's or a voucher's does: a key written before the transaction that may
/// be refused would be a key for a drive nobody was given (ARCH28 RF24).
pub(crate) async fn signup_response_tx<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    name: &str,
    member: &str,
    drive_token: &str,
    now: i64,
) -> Result<(J, Tx), Response> {
    let cfg = svc.config();
    // the endpoint clients go to and the box key long-lived secrets are sealed to: a block row a
    // master signed (RCONTROL17 RC1, RC5)
    let block = verified_block(svc, drive.block_id, now).await?;
    let endpoint = block.endpoint.clone();
    let canary = svc
        .dbs
        .ctl
        .query(
            "select * from buckets where name = ?",
            args![drive.bucket.clone()],
        )
        .await
        .map_err(db_err)?;
    let (is_canary, read_only) = canary
        .first()
        .map(|r| (r.bool("canary"), r.bool("read_only")))
        .unwrap_or((false, false));
    let read_only_reason = read_only_reason(canary.first(), &drive.status);
    let (nodes, failover) = node_list(svc, drive.block_id, is_canary, now).await?;
    // the cluster map a client names in its requests (`x-azlin-map`): a node answers 409 with the
    // newer epoch once the map moved on, and the client fetches that one
    let map = crate::tiers::view(svc, now)
        .await
        .map
        .as_ref()
        .map(|m| json!({"cluster": m.cluster, "epoch": m.epoch, "hash": m.hash}));
    let master = svc.current_master().await?;
    let mut key = Tx::new();
    let (auth, credentials) = if cfg.long_lived {
        // Today's AzDrive (before C5): a long-lived key, shown once (§10.1).
        let akid = format!(
            "{}{}",
            creds::LONG_LIVED_PREFIX,
            azlin_proto::b32(&azlin_proto::random_vec(10)).to_ascii_uppercase()
        );
        let secret = azlin_proto::b64url(&azlin_proto::random_vec(30));
        let sealed = keys::seal_to_b64(&block.box_pubkey, secret.as_bytes())
            .map_err(|e| Response::error(500, "internal", e.to_string()))?;
        let expires_at = now + 366 * 86_400;
        // signed by the current generation: nodes accept no unsigned key (§4.9)
        let fields = AccessKeyFields {
            id: &akid,
            bucket: &drive.bucket,
            perms: "rw",
            created_at: now,
            expires_at,
            secret_sealed: &sealed,
        };
        let sig = master.sign_access_key(&fields);
        key = sealed_key_insert(&fields, &sig, block.id, &block.box_pubkey);
        (
            json!({"type": "keyring"}),
            json!({"access_key_id": akid, "secret_access_key": secret}),
        )
    } else {
        let c = issue_creds(&master, drive.block_id, drive, member, now);
        (
            json!({"type": "azlin", "drive_id": drive.id, "account_url": cfg.base_url}),
            json!({"access_key_id": c.access_key_id, "secret_access_key": c.secret_access_key.expose(), "session_token": c.session_token.expose(), "expires_at": azlin_proto::time::rfc3339(c.expires_at)}),
        )
    };
    let mut out = json!({
        "drive": {
            "id": drive.id,
            "name": name,
            "location": {"kind": "s3", "endpoint": endpoint, "region": "us-east-1", "bucket": drive.bucket, "path_style": true, "auth": auth}
        },
        "credentials": credentials,
        "failover": failover,
        "nodes": nodes,
        "quota_bytes": drive.quota_bytes,
        "read_only": read_only || drive.status == "read_only",
        "read_only_reason": read_only_reason,
        "period_until": drive.period_until.map(azlin_proto::time::rfc3339),
        // every device sees a pending recovery-key lockdown at its refresh (F12): the owner's
        // other devices say so at once
        "lockdown_pending_until": drive.lockdown_pending_until.map(azlin_proto::time::rfc3339),
        "drive_token": drive_token,
        "tier": drive.tier,
        "map": map,
    });
    // a banned drive's answer names the ban: the app shows it at any refresh (CONTRACT ban v1)
    if let Some(b) = &drive.ban {
        crate::ban::add_fields(&mut out, b);
        out["read_only"] = json!(true);
    }
    // the newest restore of the bucket: the client takes an older index as it, once (V3)
    out["restore"] = restore_answer(svc, &drive.bucket, now).await?;
    // its owner closes it: every device shows it and can call it off
    if let Some(closing) = crate::close::running(svc, &drive.id, UnixSecs::new(now)).await? {
        out["closing"] = serde_json::to_value(&closing).unwrap_or(J::Null);
    }
    // the policy's steps this drive has reached, numbered (V7)
    let notices =
        crate::policy::notices(&drive.status, drive.period_until, drive.ban.as_ref(), now);
    out["notices"] = crate::policy::notices_json(&notices);
    Ok((out, key))
}

/// Why the drive takes no writes, as the refresh and the status name it (`read_only_reason`):
/// the bucket row's reason while it is read-only, else unpaid for a drive whose period ran out;
/// none for a writable drive.
fn read_only_reason(
    bucket: Option<azlin_proto::hrana::Row<'_>>,
    status: &str,
) -> Option<&'static str> {
    match bucket {
        Some(r) if r.bool("read_only") => Some(
            r.opt_str("read_only_reason")
                .map(|why| ReadOnlyWhy::from_wire(&why))
                .unwrap_or_default()
                .as_str(),
        ),
        _ if status == "read_only" => Some(ReadOnlyWhy::Unpaid.as_str()),
        _ => None,
    }
}

/// The newest restore announcement of `bucket` a token master signed, as clients get it, or
/// null (azlin_proto::announce).
pub async fn restore_answer<H: HttpPost>(
    svc: &Service<H>,
    bucket: &str,
    now: i64,
) -> Result<J, Response> {
    let masters = svc.verifying_masters(now).await?;
    azlin_proto::announce::answer_for(&svc.dbs.ctl, bucket, &masters)
        .await
        .map_err(db_err)
}

/// Creates the drive, its bucket and the first token family on the spot: the dev signup
/// (`POST /v1/drives`). Paid and voucher signups take a drive of the pool instead (D37, pool.rs).
pub async fn create_drive<H: HttpPost>(
    svc: &Service<H>,
    tier_id: &str,
    canary: bool,
    months_paid: i64,
    recovery_pubkey: Option<String>,
    now: i64,
) -> Result<(Drive, String), Response> {
    let (tier, quota) =
        tiers::quota_of(tier_id).ok_or_else(|| Response::error(400, "bad_tier", "unknown tier"))?;
    let (block_id, _) = pick_block(svc).await?;
    let id = azlin_proto::random_id("d_");
    let bucket = format!("d-{}", &id[2..]);
    // a day's start only (D37); first month free from tomorrow, then whatever was prepaid (§13.4)
    let day = azlin_proto::time::day_start(now);
    let period_until = day + 86_400 + (1 + months_paid) * 30 * 86_400;
    let master = svc.current_master().await?;
    let row = Bucket {
        name: bucket.clone(),
        block_id,
        quota_bytes: azlin_proto::units::ByteSize::from_i64(quota).unwrap_or_default(),
        read_only: false,
        canary,
        created_at: day,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
    };
    let fields = rowsig::DriveFields {
        id: id.clone(),
        bucket: bucket.clone(),
        tier: tier.clone(),
        quota_bytes: entitlement::quota(quota),
        status: "active".into(),
        period_until: Some(entitlement::day(period_until)),
    };
    let mut stmts = vec![
        rowsig::bucket_insert(&master, &row),
        azlin_proto::private::rows::drive_insert(&master, &fields, block_id, entitlement::day(day)),
    ];
    // its first recovery key, MAC'd (D51, AZLINSEC17 F25)
    if let Some(pk) = recovery_pubkey {
        stmts.extend(recovery::first_key(&master, &id, pk, now));
    }
    // and its owner's first token family, MAC'd by the current master (AZLINSEC17 F25): the bucket,
    // the drive, the key and the family are one fact, one transaction (REVIEW28 X-AR1-13) - a
    // failure between them left a bucket with no drive, or a drive nobody can open
    let planned = plan_family(&master, &id, OWNER_MEMBER, now);
    stmts.extend(planned.stmts);
    svc.dbs.accounts.transaction(&stmts).await.map_err(db_err)?;
    let drive = Drive {
        id: id.clone(),
        bucket,
        block_id,
        tier,
        quota_bytes: quota,
        status: "active".into(),
        recovery_pubkey: None,
        recovery_mac: None,
        period_until: Some(period_until),
        lockdown_pending_until: None,
        ban: None,
        version: 1,
        mac: Some(rowsig::row_mac(&master, &rowsig::drive_msg(&fields, 1))),
    };
    Ok((drive, planned.token.expose_owned()))
}

/// `POST /v1/drives` (dev only): a drive without payment.
pub async fn create_dev<H: HttpPost>(svc: &Service<H>, req: &Request, now: i64) -> ApiResult {
    if !svc.config().dev {
        return Err(Response::error(
            404,
            "not_found",
            "signups go through /v1/checkout",
        ));
    }
    let body = req.json();
    let tier = body.get("tier").and_then(|t| t.as_str()).unwrap_or("100GB");
    let name = body
        .get("name")
        .and_then(|t| t.as_str())
        .unwrap_or("Azlin Storage");
    let canary = body
        .get("canary")
        .and_then(|c| c.as_bool())
        .unwrap_or(false);
    let recovery = match body.get("recovery_pubkey") {
        Some(_) => Some(recovery::pubkey_of(&body)?),
        None => None,
    };
    let (drive, token) = create_drive(svc, tier, canary, 0, recovery, now).await?;
    Ok(Response::json(
        201,
        signup_response(svc, &drive, name, OWNER_MEMBER, &token, now).await?,
    ))
}

/// `POST /v1/drives/{id}/credentials`: rotate the token, issue 12 h credentials, return the node list.
/// Everything that can fail runs before the rotation, and a refusal before it says
/// `"spent": false`: the device keeps its token.
pub async fn refresh<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let (caller, answer) = refresh_checks(svc, id, req, now).await.map_err(not_spent)?;
    let token = rotate(svc, &caller, now).await?;
    Ok(token.into_answer(answer))
}

/// The refresh up to its rotation: the checks, every write that may fail, and the whole answer
/// but its token.
async fn refresh_checks<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> Result<(Caller, J), Response> {
    let mut drive = load_drive(svc, id).await?;
    // the caller first: a request without a token of this drive hands nothing over (RCONTROL17
    // RC16)
    let mut caller = authenticate_as(svc, id, req, now, Use::Refresh).await?;
    // a recovery-key lockdown whose 48 h are over hands the drive over first, as the tick would:
    // the pending device gets the drive as soon as it is due. Its credentials are then issued after
    // the hand-over's revocation row, which would cut them off otherwise.
    let mut issued_at = now;
    if drive.lockdown_pending_until.is_some_and(|u| u <= now) {
        finish_lockdown(svc, &drive.id, &drive.bucket, now).await?;
        drive = load_drive(svc, id).await?;
        // the hand-over revoked the other families and made the pending one the owner's
        caller = authenticate_as(svc, id, req, now, Use::Refresh).await?;
        issued_at = after_revocation(UnixSecs::new(now));
    }
    not_pending(&drive, &caller.member)?;
    // a banned drive's grace over: no credentials at all (CONTRACT ban v1)
    if let Some(b) = drive.ban.as_ref().filter(|b| b.locked(now)) {
        return Err(crate::ban::drive_banned(b));
    }
    // a locked drive: no credentials until its owner gets it back; the device keeps its token
    // and is told where the drive stands
    if crate::archive::is_locked(&drive.status) {
        let archive = crate::archive::current(&svc.dbs.accounts, &drive.id)
            .await
            .map_err(db_err)?;
        let wire = crate::archive::wire(&drive, archive.as_ref());
        return Err(crate::archive::refused_refresh(wire));
    }
    let mut d = drive.clone();
    // a pool drive's first refresh is its first use (pool.rs): from now on it counts as active; a
    // refresh that came first (or the row moved on) leaves it as it is, and the drive is read again
    // (WO-1: the status is MAC'd, so the change is a compare-and-set on the drive's version)
    if d.status == "pool" {
        let written = entitlement::change(svc, entitlement::day(now), id, |f| {
            if f.status != "pool" {
                return false;
            }
            f.status = "active".into();
            true
        })
        .await?;
        match written {
            // the row as written: the later steps of this refresh are compare-and-sets on it
            azlin_proto::private::rows::DriveWrite::Written {
                after,
                version,
                mac,
                ..
            } => {
                d.status = after.status;
                d.version = version;
                d.mac = Some(mac);
            }
            _ => d = load_drive(svc, id).await?,
        }
    }
    // Unpaid past the grace period: read-only credentials (§4.9), never a deletion (V7). The
    // step is in the drive's log once, whichever device's refresh made it. The drive's step, its
    // log line and the bucket's unpaid hold are one transaction, guarded by the period as read
    // (K2-18): a payment between the read and now moved it, and the drive stays writable.
    if crate::policy::read_only_due(&d.status, d.period_until, now) {
        let period_until = d.period_until.unwrap_or(0);
        let detail = crate::policy::read_only_detail(period_until);
        // the drive's step is MAC'd (WO-1) and applies only to the row as it was loaded: a payment
        // that came between moved its version, and the drive stays writable
        let master = svc.current_master().await?;
        let (_, step) = d.row().step(&master, |f| f.status = "read_only".into());
        let mut with = Tx::new();
        with.push(step)
            .check(Check::Changed(1), "the drive was paid or marked meanwhile")
            .push(crate::archive::logged_if_changed(
                id,
                now,
                "read_only",
                &detail,
            ));
        let hold = |_: &mut Bucket, holds: &mut Holds| holds.hold(ReadOnlyWhy::Unpaid);
        match change_bucket_with(svc, &d.bucket, UnixSecs::new(now), &with, hold).await? {
            // paid meanwhile, or the tick marked it: the drive as it is now
            rowsig::BucketWrite::Refused(_) => d = load_drive(svc, id).await?,
            _ => d.status = "read_only".into(),
        }
    }
    // a drive that is paid does not stay read-only on its bucket (MONEY2-8)
    if d.status == "active" && d.period_until.is_some_and(|p| p > now) {
        lift_stale_unpaid_hold(svc, &d, UnixSecs::new(now)).await;
    }
    let body = req.json();
    let name = body
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or("Azlin Storage");
    // the whole answer before the token is spent (the block it names checked there, RCONTROL17
    // RC5); the rotation fills its token in
    let mut answer = signup_response(svc, &d, name, &caller.member, "", issued_at).await?;
    let expires = family_expires_at(azlin_proto::time::day_start(now), d.period_until);
    answer["family_expires_at"] = serde_json::to_value(azlin_contract::Deadline {
        at: azlin_contract::Rfc3339::from_unix(expires),
        kind: azlin_contract::DeadlineKind::FamilyIdle,
    })
    .unwrap_or(J::Null);
    Ok((caller, answer))
}

/// A drive that is paid - active, its period ahead, as its MAC vouches for it - whose bucket still
/// carries the unpaid hold (MONEY2-8): the payment (a period token's redemption, a voucher, a tier
/// change) committed the drive's new period, and the lift of the hold, a statement of its own after
/// that commit, did not go in (the bucket update answered 503, the invocation was cut). The nodes
/// enforce the bucket's hold for every key of it, so a customer who paid stayed read-only until the
/// app happened to retry the redemption, if it ever did; the app's own refresh lifts it now, and so
/// for every path that pays. Only the unpaid hold is lifted (a pending lockdown or an operator's
/// freeze holds on), and only while the drive is still as it was read. Best effort: a refresh never
/// fails for it - a failure is logged and judged again at the next one. A bucket without the hold
/// is not written (no new signed version per refresh).
async fn lift_stale_unpaid_hold<H: HttpPost>(
    svc: &Service<H>,
    d: &Drive,
    now: UnixSecs<WorkerClock>,
) {
    let now = now.get();
    let held = match rowsig::read_bucket(&svc.dbs.ctl, &d.bucket).await {
        Ok(Some(row)) => row.holds.has(ReadOnlyWhy::Unpaid),
        Ok(None) => false,
        Err(e) => {
            crate::log_err(&format!(
                "drive {}: its bucket's hold was not read: {e}",
                d.id
            ));
            return;
        }
    };
    if !held {
        return;
    }
    let mut with = Tx::new();
    with.check(d.row().unchanged(), entitlement::MOVED);
    let lift = |_: &mut Bucket, holds: &mut Holds| holds.lift(ReadOnlyWhy::Unpaid);
    match change_bucket_with(svc, &d.bucket, UnixSecs::new(now), &with, lift).await {
        Ok(rowsig::BucketWrite::Written { .. }) => {}
        // the drive moved after it was read, or its bucket is gone: judged again at the next refresh
        Ok(_) => {}
        Err(e) => crate::log_err(&format!(
            "drive {}: a paid drive's unpaid hold was not lifted: {}",
            d.id,
            crate::error_code(&e)
        )),
    }
}

pub async fn info<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let (_, member) = authenticate_read(svc, id, req, now).await?;
    // a pending family's status is its lockdown's, nothing more (D42): no tier, quota or the
    // owner's devices before the hand-over
    if member == RECOVERY_PENDING {
        return Ok(Response::json(
            200,
            json!({
                "id": drive.id,
                "status": "lockdown_pending",
                "lockdown_pending_until": drive.lockdown_pending_until.map(azlin_proto::time::rfc3339),
                "you": member,
            }),
        ));
    }
    let members = members(svc, id, now).await?;
    let ro = svc
        .dbs
        .ctl
        .query(
            "select * from buckets where name = ?",
            args![drive.bucket.clone()],
        )
        .await
        .map_err(db_err)?;
    let b = ro.first();
    let read_only_reason = read_only_reason(b, &drive.status);
    let mut out = json!({
            "id": drive.id,
            "tier": drive.tier,
            "quota_bytes": drive.quota_bytes,
            "read_only": b.map(|r| r.bool("read_only")).unwrap_or(false) || drive.status == "read_only",
            "read_only_reason": read_only_reason,
            "canary": b.map(|r| r.bool("canary")).unwrap_or(false),
            "retention_days": b.map(|r| r.i64("retention_days")).unwrap_or(14),
            // a handed-out pool drive before its first refresh is an active one (pool.rs)
            "status": if drive.status == "pool" { "active" } else { drive.status.as_str() },
            "period_until": drive.period_until.map(azlin_proto::time::rfc3339),
            "lockdown_pending_until": drive.lockdown_pending_until.map(azlin_proto::time::rfc3339),
            "you": member,
            "members": members.iter().filter(|m| m.is_live()).map(Member::to_json).collect::<Vec<_>>(),
            "usage_bytes": J::Null,
    });
    // a banned drive's status names the ban (CONTRACT ban v1)
    if let Some(ban) = &drive.ban {
        crate::ban::add_fields(&mut out, ban);
    }
    out["restore"] = restore_answer(svc, &drive.bucket, now).await?;
    if let Some(closing) = crate::close::running(svc, id, UnixSecs::new(now)).await? {
        out["closing"] = serde_json::to_value(&closing).unwrap_or(J::Null);
    }
    let mut notices =
        crate::policy::notices(&drive.status, drive.period_until, drive.ban.as_ref(), now);
    // a locked drive's status says where it stands: since when, the day its period must reach,
    // whether its owner proved it, and that its files come back (restore pending)
    if crate::archive::is_locked(&drive.status) {
        let archive = crate::archive::current(&svc.dbs.accounts, &drive.id)
            .await
            .map_err(db_err)?;
        let wire = crate::archive::wire(&drive, archive.as_ref());
        notices = crate::policy::locked_notices(wire.locked_at.unix());
        out["archive"] = serde_json::to_value(&wire).unwrap_or(J::Null);
    }
    out["notices"] = crate::policy::notices_json(&notices);
    Ok(Response::json(200, out))
}

/// Who `POST /v1/drives/{id}/members` is to add.
enum NewMember {
    /// Another device, with the name it is given or one of the server's.
    Device(Option<String>),
    /// The bridge of the asking device.
    Bridge,
}

impl NewMember {
    fn of(body: &J) -> Result<NewMember, Response> {
        let word = |field: &str| {
            let word = body.get(field).and_then(|m| m.as_str()).map(str::trim);
            word.filter(|m| !m.is_empty()).map(String::from)
        };
        let bad = |why: &str| Err(Response::error(400, "bad_request", why));
        match (word("kind").as_deref(), word("member")) {
            (None, given) => {
                if let Some(name) = &given {
                    member_name_ok(name)?;
                }
                Ok(NewMember::Device(given))
            }
            (Some(BRIDGE_KIND), None) => Ok(NewMember::Bridge),
            (Some(BRIDGE_KIND), Some(_)) => bad("a bridge gets its name from its device"),
            (Some(_), _) => bad("the kind of a new member: bridge, or none for a device"),
        }
    }
}

pub async fn add_member<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let (family, member) = authenticate(svc, id, req, now).await?;
    not_pending(&drive, &member)?;
    crate::ban::not_banned(&drive)?;
    crate::archive::not_locked(&drive)?;
    let new = NewMember::of(&req.json())?;
    // the same request again (its answer was lost): the same member, its family rotated
    let once = Once::of(req, IdempotentScope::AddMember, &format!("family:{family}"))?;
    if let Some(kept) = once.kept(svc, now).await? {
        return answer_again(svc, id, &once, kept, now).await;
    }
    let name = match new {
        NewMember::Device(given) => given.unwrap_or_else(|| azlin_proto::random_id("m_")),
        NewMember::Bridge => {
            let mark = azlin_proto::b32(&azlin_proto::random_vec(BRIDGE_MARK_LEN * 5 / 8));
            bridge_name(&mark, &member)
        }
    };
    // bounded (RCONTROL17 RC18): a device is removed before one past the limit is added
    let devices: usize = members(svc, id, now)
        .await?
        .iter()
        .map(|m| m.live_families.len())
        .sum();
    if i64::try_from(devices).unwrap_or(i64::MAX) >= DEVICES_MAX {
        let why = format!("a drive takes at most {DEVICES_MAX} devices: remove one first");
        return Err(Response::error(409, "too_many_devices", why));
    }
    // MAC'd by the current master (AZLINSEC17 F25)
    let master = svc.current_master().await?;
    let planned = plan_family(&master, id, &name, now);
    let body = json!({ "member": name });
    let kept = Kept::Family {
        family: planned.family.clone(),
        generation: 0,
        status: 201,
        body: body.clone(),
    };
    // only while the asking device is still the drive's and the drive not banned (ARCH27
    // K2-15): a lockdown, a removal or a ban that came after the checks above revoked it, and the
    // device it adds does not outlive that; the device limit counted with the new family
    let live = Guard::Exists(
        "select 1 from drive_tokens t join drives d on d.id = t.drive where t.family = ? and t.revoked_at is null and d.id = ? and d.ban_until is null and (select count(*) from drive_tokens where drive = d.id and revoked_at is null) <= ?",
        args![family.clone(), id, DEVICES_MAX],
    );
    let written = once
        .commit(svc, planned.stmts, live, vec![], &kept, now)
        .await?;
    if matches!(written, Committed::GuardFailed) {
        // what changed meanwhile, as it is now: nothing was written
        crate::ban::not_banned(&load_drive(svc, id).await?)?;
        let sql = "select 1 as live from drive_tokens where family = ? and revoked_at is null";
        let live = svc
            .dbs
            .accounts
            .query(sql, args![family])
            .await
            .map_err(db_err)?;
        if live.is_empty() {
            let why = "this device was removed from the drive";
            return Err(Response::error(401, "credentials_revoked", why));
        }
        let why = format!("a drive takes at most {DEVICES_MAX} devices: remove one first");
        return Err(Response::error(409, "too_many_devices", why));
    }
    granted(
        svc,
        id,
        &once,
        written,
        planned.token.expose_owned(),
        201,
        body,
        now,
    )
    .await
}

/// What a drive's member is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MemberState {
    /// A live family used within [`FAMILY_IDLE_SECS`].
    Active,
    /// Live families, none used within [`FAMILY_IDLE_SECS`].
    Idle,
    /// Removed, or every family revoked (by a lockdown, a reuse): it opens nothing.
    Revoked { at: i64, why: String },
}

/// A drive's member (a device, or the devices a claim code picked up as `owner`): the one view
/// of `drive_members` and `drive_tokens` that the drive's info, the device limit and a removal
/// read, so a revoked family never counts as a device anywhere.
#[derive(Debug, Clone)]
pub(crate) struct Member {
    pub id: String,
    pub role: String,
    pub added_at: i64,
    /// Its families that are not revoked.
    pub live_families: Vec<String>,
    pub state: MemberState,
}

impl Member {
    pub(crate) fn is_live(&self) -> bool {
        !matches!(self.state, MemberState::Revoked { .. })
    }

    fn to_json(&self) -> J {
        let mut out = json!({
            "member": self.id,
            "role": self.role,
            "added_at": azlin_proto::time::rfc3339(self.added_at),
            "devices": self.live_families.len(),
        });
        let state = match &self.state {
            MemberState::Active => "active",
            MemberState::Idle => "idle",
            MemberState::Revoked { at, why } => {
                out["revoked_at"] = json!(azlin_proto::time::rfc3339(*at));
                out["why"] = json!(why);
                "revoked"
            }
        };
        out["state"] = json!(state);
        if let MemberName::BridgeOf(device) = MemberName::of(&self.id) {
            out["bridge_of"] = json!(device);
        }
        out
    }
}

/// The members of `drive` with their state at `now`, in the order they were added.
pub(crate) async fn members<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    now: i64,
) -> Result<Vec<Member>, Response> {
    let sql = "select m.member, m.role, m.added_at, m.removed_at, t.family, t.last_used_at, t.revoked_at, t.revoked_reason from drive_members m left join drive_tokens t on t.drive = m.drive and t.member = m.member where m.drive = ? order by m.added_at, m.member";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![drive])
        .await
        .map_err(db_err)?;
    // one row per family (or one without a family): grouped by member
    struct Seen {
        removed_at: Option<i64>,
        used: Option<i64>,
        revoked: Option<(i64, String)>,
    }
    let mut out: Vec<(Member, Seen)> = Vec::new();
    for r in rows.iter() {
        let id = r.str("member");
        let at = out.iter().position(|(m, _)| m.id == id);
        let at = match at {
            Some(at) => at,
            None => {
                let member = Member {
                    id: id.clone(),
                    role: r.str("role"),
                    added_at: r.i64("added_at"),
                    live_families: Vec::new(),
                    state: MemberState::Active,
                };
                let seen = Seen {
                    removed_at: r.opt_i64("removed_at"),
                    used: None,
                    revoked: None,
                };
                out.push((member, seen));
                out.len() - 1
            }
        };
        let (member, seen) = &mut out[at];
        let Some(family) = r.opt_str("family") else {
            continue;
        };
        match r.opt_i64("revoked_at") {
            None => {
                member.live_families.push(family);
                seen.used = seen.used.max(r.opt_i64("last_used_at"));
            }
            Some(at) => {
                if seen.revoked.as_ref().is_none_or(|(last, _)| at > *last) {
                    let why = r
                        .opt_str("revoked_reason")
                        .unwrap_or_else(|| String::from("revoked"));
                    seen.revoked = Some((at, why));
                }
            }
        }
    }
    Ok(out
        .into_iter()
        .map(|(mut member, seen)| {
            member.state = if let Some(at) = seen.removed_at {
                MemberState::Revoked {
                    at,
                    why: String::from("removed"),
                }
            } else if member.live_families.is_empty() {
                let (at, why) = seen
                    .revoked
                    .unwrap_or((member.added_at, String::from("no device")));
                MemberState::Revoked { at, why }
            } else if seen
                .used
                .is_some_and(|used| now - used < FAMILY_IDLE_SECS.to_i64())
            {
                MemberState::Active
            } else {
                MemberState::Idle
            };
            member
        })
        .collect())
}

/// `DELETE /v1/drives/{id}/members/{member}`: one device out, from another of the drive's
/// devices - its families revoked, a signed revocation that cuts off the credentials made for
/// it, `removed_at` set and logged, in one transaction, and its bridges with it. Never the asking
/// device's own member (a lockdown is for that) nor a name of the server's own; a bridge may take
/// itself out. 200 `{"removed", "removed_at", "bridges"}`; the same request again answers the same.
pub async fn remove_member<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    target: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let Caller { family, member, .. } = authenticate_as(svc, id, req, now, Use::TakeOut).await?;
    not_pending(&drive, &member)?;
    if target != member && matches!(MemberName::of(&member), MemberName::BridgeOf(_)) {
        return Err(bridge_changes_none());
    }
    let once = Once::of(
        req,
        IdempotentScope::RemoveMember,
        &format!("family:{family}"),
    )?;
    if let Some(kept) = once.kept(svc, now).await? {
        return removed_again(svc, id, target, kept).await;
    }
    let bridge = matches!(MemberName::of(target), MemberName::BridgeOf(_));
    if !bridge {
        member_name_ok(target)?;
    }
    if target == member && !bridge {
        let why = "this device's own member: remove it from another device, or lock the drive down";
        return Err(Response::error(409, "own_member", why));
    }
    let members = members(svc, id, now).await?;
    let live = |m: &&Member| m.is_live();
    // Not one that asks for another device: only the bridges of the device that goes.
    let bridges: Vec<String> = members
        .iter()
        .filter(live)
        .filter(|m| MemberName::of(&m.id) == MemberName::BridgeOf(target))
        .map(|m| m.id.clone())
        .collect();
    if !members.iter().filter(live).any(|m| m.id == target) {
        return Err(Response::error(
            404,
            "no_such_member",
            "the drive has no such device",
        ));
    }
    let master = svc.current_master().await?;
    let mut stmts = Vec::new();
    for gone in std::iter::once(target).chain(bridges.iter().map(String::as_str)) {
        stmts.extend([
            Stmt::new(
                "update drive_members set removed_at = ? where drive = ? and member = ? and removed_at is null",
                args![now, id, gone],
            ),
            azlin_proto::private::rows::family_revoke("drive = ? and member = ?", args![id, gone], now, "removed"),
            revocation(&master, id, Some(gone.to_string()), UnixSecs::<WorkerClock>::new(now)),
            azlin_proto::private::stmts::lockdown_log(id, now, "remove_member", &member, Some(gone)),
        ]);
    }
    let body = json!({ "removed": target, "removed_at": azlin_proto::time::rfc3339(now), "bridges": bridges });
    let kept = Kept::Answer {
        status: 200,
        body: body.clone(),
    };
    match once
        .commit(svc, stmts, Guard::Always, vec![], &kept, now)
        .await?
    {
        Committed::Written(_) => {}
        Committed::Repeat(kept) => return removed_again(svc, id, target, kept).await,
        Committed::GuardFailed => {
            return Err(Response::error(503, "try_again", "try the request again"))
        }
    }
    for gone in std::iter::once(target).chain(bridges.iter().map(String::as_str)) {
        removal_follow_up(svc, id, gone, now).await?;
        revoke_after_commit(svc, id, gone, UnixSecs::new(now)).await;
    }
    Ok(Response::json(200, body))
}

/// The second revocation of a removed member, stamped with the clock AFTER the removal's commit
/// (EDGE2-3). The first row leads the request's START by the lead ([`creds::REVOCATION_LEAD_SECS`]),
/// which is an assumption about request timing: a refresh of the removed device that began more than
/// the lead after the removal began and committed before it (a control database under load: the
/// removal makes several calls) minted credentials issued after that row's `not_before`, covered by
/// none. A refresh that committed before this removal's commit began before the second now, so a row
/// dated now covers its credentials whatever the removal's duration. A failed write is logged and the
/// first row stands; a removal that took more than half the lead from its start to its commit is said
/// as an error event: the lead is closer to its limit than anyone measured.
async fn revoke_after_commit<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    member: &str,
    started: UnixSecs<WorkerClock>,
) {
    let after = svc.clock_after(started);
    let took = after.get() - started.get();
    if took > creds::REVOCATION_LEAD_SECS.to_i64() / 2 {
        let what = format!(
            "a member removal took {took} s from its start to its commit: the revocation lead ({} s) is close to what a request takes",
            creds::REVOCATION_LEAD_SECS.to_i64()
        );
        svc.record(
            &[crate::Problem::new(crate::EVENT_TICK, what)],
            started.get(),
        )
        .await;
    }
    // the same second again is the same row: nothing to add
    if took <= 0 {
        return;
    }
    let master = match svc.current_master().await {
        Ok(m) => m,
        Err(e) => {
            crate::log_err(&format!(
                "remove member: no master for the second row: {}",
                crate::error_code(&e)
            ));
            return;
        }
    };
    let row = revocation(&master, drive, Some(member.to_string()), after);
    if let Err(e) = svc.dbs.ctl.execute(&row.sql, row.args).await {
        crate::log_err(&format!(
            "remove member: the second revocation was not written (the first stands): {e}"
        ));
    }
}

/// What a removal writes after its transaction, harmless when done again: the member's
/// families revoked at `at`, MAC'd as revoked.
async fn removal_follow_up<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    target: &str,
    at: i64,
) -> Result<(), Response> {
    let master = svc.current_master().await?;
    let filter = "drive = ? and member = ?";
    azlin_proto::private::rows::mac_revoked_families(
        &svc.dbs.accounts,
        &master,
        filter,
        args![drive, target],
        at,
    )
    .await
    .map_err(db_err)?;
    Ok(())
}

/// A removal asked again: its follow-up done once more (at the member's `removed_at`), the
/// first answer.
async fn removed_again<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    target: &str,
    kept: Kept,
) -> ApiResult {
    let Kept::Answer { status, body } = kept else {
        return Err(Response::error(
            500,
            "internal",
            "a removal's answer names a family",
        ));
    };
    let bridges: Vec<&str> = body["bridges"].as_array().map(|all| all.iter().filter_map(J::as_str).collect()).unwrap_or_default();
    for gone in std::iter::once(target).chain(bridges) {
        let sql = "select removed_at from drive_members where drive = ? and member = ?";
        let rows = svc
            .dbs
            .accounts
            .query(sql, args![drive, gone])
            .await
            .map_err(db_err)?;
        if let Some(at) = rows.first().and_then(|r| r.opt_i64("removed_at")) {
            removal_follow_up(svc, drive, gone, at).await?;
        }
    }
    Ok(Response::json(status, body))
}

/// The answer of a grant whose family was planned with the first token `token`: `body` with it
/// as `status` once written, the first answer when the same request came first.
async fn granted<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    once: &Once,
    written: Committed,
    token: String,
    status: u16,
    mut body: J,
    now: i64,
) -> ApiResult {
    match written {
        Committed::Written(_) => {
            body["drive_token"] = json!(token);
            Ok(Response::json(status, body))
        }
        Committed::Repeat(kept) => answer_again(svc, drive, once, kept, now).await,
        Committed::GuardFailed => Err(Response::error(503, "try_again", "try the request again")),
    }
}

/// A member name a device may give: never one the server gives itself - `recovery-pending` (the
/// recovery hand-over trusts that family), `ctl:...` (an operator's credential, which a banned
/// bucket's node lets delete), `recovery:...` (a recovery key in the drive's log) or `bridge-...` (the
/// bridge of a device); one line of
/// at most 64 characters.
fn member_name_ok(name: &str) -> Result<(), Response> {
    let reserved =
        name == RECOVERY_PENDING || name.starts_with("ctl:") || name.starts_with("recovery:") || name.starts_with(BRIDGE_PREFIX);
    if reserved {
        let why = "that member name is the server's own";
        return Err(Response::error(400, "bad_request", why));
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        let why = "a member name: one line, up to 64 characters";
        return Err(Response::error(400, "bad_request", why));
    }
    Ok(())
}

/// `POST /v1/drives/{id}/claim {"ticket"}` (no token: the ticket of the sealed signup, CASHBAN17):
/// a token family of the claiming computer's own, the way an added member gets one, so two
/// computers that open the same sealed signup are two devices, not one family that the second's
/// refresh revokes as a reuse. At most [`pool::CLAIMS_MAX`], within [`pool::CLAIM_WINDOW_SECS`]
/// of the first; each logged. 201 `{"member", "drive_token", "claims_left"}`.
pub async fn claim<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let body = req.json();
    let ticket = body.get("ticket").and_then(|t| t.as_str()).unwrap_or("");
    let unknown = || Response::error(401, "unauthorized", "unknown claim ticket");
    let sql = "select * from drive_claims where drive = ?";
    // a database without the table is behind the code (503), not a ticket nobody holds
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![id])
        .await
        .map_err(db_err)?;
    let row = rows.first().ok_or_else(unknown)?;
    let hash = row.text("ticket_hash").map_err(row_err)?;
    if ticket.is_empty() || !azlin_proto::ct_eq(token_hash(ticket).as_bytes(), hash.as_bytes()) {
        return Err(unknown());
    }
    // only a ticket a token master MAC'd for this drive (AZLINSEC17 F25)
    let mac = row.opt_str("mac");
    let msg = rowsig::claim_msg(id, &hash);
    if !rowsig::mac_ok(&svc.verifying_masters(now).await?, &msg, mac.as_deref()) {
        return Err(unverified("claim ticket", mac.is_none()));
    }
    crate::ban::not_banned(&drive)?;
    crate::archive::not_locked(&drive)?;
    // the same pick-up asked again (its answer was lost): the same family, counted once - also
    // when it was the last one
    let once = Once::of(req, IdempotentScope::Claim, &format!("ticket:{hash}"))?;
    if let Some(kept) = once.kept(svc, now).await? {
        return answer_again(svc, id, &once, kept, now).await;
    }
    let taken = row.int("claims").map_err(row_err)?;
    if taken >= pool::CLAIMS_MAX {
        let why = format!(
            "this drive was picked up {} times already",
            pool::CLAIMS_MAX
        );
        return Err(Response::error(409, "claims_used", why));
    }
    if row.opt_i64("until").is_some_and(|u| now >= u) {
        let why = "the pick-ups of this drive ended 30 days after the first";
        return Err(Response::error(410, "claim_expired", why));
    }
    let until = azlin_proto::time::day_start(now) + pool::CLAIM_WINDOW_SECS.to_i64();
    // MAC'd by the current master (AZLINSEC17 F25)
    let master = svc.current_master().await?;
    let n = taken + 1;
    // each pick-up a member of its own: one computer can be removed from another, and the
    // removal of one leaves the others (the count makes the name unique on the drive)
    let member = format!("{PICKUP_PREFIX}{n}");
    let planned = plan_family(&master, id, &member, now);
    let detail = format!("pick-up {n} of {}", pool::CLAIMS_MAX);
    // counted with its family and its log in one transaction, from the count it saw: two at once
    // cannot both be the third, and a family that is not made counts no pick-up
    let count = Stmt::new(
        "update drive_claims set claims = claims + 1, until = coalesce(until, ?) where drive = ? and claims = ?",
        args![until, id, taken],
    );
    let mut made = planned.stmts;
    made.push(azlin_proto::private::stmts::lockdown_log(
        id,
        now,
        "claim",
        "ticket",
        Some(&*detail),
    ));
    let body = json!({"member": member, "claims_left": pool::CLAIMS_MAX - n});
    let kept = Kept::Family {
        family: planned.family.clone(),
        generation: 0,
        status: 201,
        body: body.clone(),
    };
    let written = once
        .commit(svc, vec![count], Guard::Changed, made, &kept, now)
        .await?;
    if matches!(written, Committed::GuardFailed) {
        let why = "another pick-up came first; try again";
        return Err(Response::error(503, "try_again", why));
    }
    granted(
        svc,
        id,
        &once,
        written,
        planned.token.expose_owned(),
        201,
        body,
        now,
    )
    .await
}

/// The most long-lived keys a drive holds at once, unrevoked and unexpired (M22).
pub const KEYS_MAX: i64 = 20;
/// Why a long-lived key's insert is refused when the asking device was revoked meanwhile.
const KEY_ASKER_GONE: &str = "the asking device was revoked meanwhile";
/// Why a long-lived key's insert is refused when the drive holds [`KEYS_MAX`] with it.
const KEYS_FULL: &str = "the drive's long-lived keys are full";

/// The unpaid drives whose grace is over (M22): read-only on the server, whether or not one of
/// their devices refreshes, so a long-lived key or credentials issued before stop writing too.
/// The drive row, guarded by its period so a drive paid meanwhile stays writable, its log line
/// and its bucket row's unpaid hold (signed, which the nodes hold every key of the bucket to) in
/// one transaction (K2-18). The hold is the unpaid period's own (K1-1): a bucket an operator froze
/// takes it beneath the operator's, which keeps naming the row. One read-only drive whose bucket
/// is writable (an older build lifted it) takes the hold on a later tick. A drive whose recovery
/// lockdown is pending takes it beside the lockdown's own hold (the lockdown's end leaves the hold where the drive's
/// signed status says, [`entitlement::standing`]). No unsigned column of the drive - `deleted_at`,
/// `lockdown_pending_until` - decides what this selects: a writer set one to hide a lapsed, signed drive from the
/// hold (X-DELTA-SCHEMA-MONEY2-2); the bucket's own signed deletion (`b.deleted_at`) and the drive's signed status do
/// the work. Nothing is deleted or revoked. Run by the tick, a hundred at a time.
///
/// The drive's entitlement is MAC'd (WO-1): each drive is acted on as its MAC vouches for it, and
/// the tick reads a slice of the whole table beside the selects below ([`entitlement::sweep`]) -
/// a plant that moved a lapsed drive's period out hides it from the selects, not from the MAC.
pub async fn read_only_lapsed<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    let cutoff = now - READ_ONLY_GRACE_SECS.to_i64();
    let sql = "select d.id from drives d join buckets b on b.name = d.bucket where b.deleted_at is null and d.period_until is not null and ((d.status = 'active' and d.period_until < ?) or (d.status = 'read_only' and b.read_only = 0)) order by d.id limit 100";
    let due = svc
        .dbs
        .accounts
        .query(sql, args![cutoff])
        .await
        .map_err(db_err)?;
    // one drive that cannot be written does not hold the others back (MONEY-APPS-14)
    let mut sweep = Sweep::default();
    for r in due.iter() {
        let done = match r.text("id") {
            Ok(id) => read_only_one(svc, &id, now).await,
            Err(e) => Err(row_err(e)),
        };
        sweep.note("an unpaid drive's hold failed", done);
    }
    let swept = entitlement::sweep(svc, entitlement::day(now), &mut sweep).await;
    sweep.note("the drives' records were not read", swept);
    sweep.end()
}

/// One drive of [`read_only_lapsed`]'s query, as its MAC vouches for it: a record that does not
/// verify is no drive to judge from - its bucket takes the unpaid hold, the row is left as it is.
async fn read_only_one<H: HttpPost>(svc: &Service<H>, id: &str, now: i64) -> Result<(), Response> {
    let read = match entitlement::check(svc, id, entitlement::day(now)).await? {
        entitlement::Checked::Gone => return Ok(()),
        entitlement::Checked::Verified(read) => read,
        entitlement::Checked::Unverified(trust) => {
            return Err(entitlement::hold_unverified(svc, id, trust, UnixSecs::new(now)).await)
        }
    };
    let f = &read.row.fields;
    let mut with = Tx::new();
    match f.status.as_str() {
        "active" => {
            let period = f.period_until.map(|t| t.get());
            if !crate::policy::read_only_due(&f.status, period, now) {
                return Ok(());
            }
            let detail = crate::policy::read_only_detail(period.unwrap_or(0));
            let master = svc.current_master().await?;
            let (_, step) = read.row.step(&master, |f| f.status = "read_only".into());
            with.push(step)
                .check(Check::Changed(1), "the drive was paid meanwhile")
                .push(crate::archive::logged_if_changed(
                    id,
                    now,
                    "read_only",
                    &detail,
                ));
        }
        // read-only already; its bucket takes the unpaid hold now, and only while the drive is as it
        // was read (K2-18): a payment between keeps it writable
        "read_only" => {
            with.check(read.row.unchanged(), PAID_MEANWHILE);
        }
        _ => return Ok(()),
    }
    // the unpaid hold, its own (K1-1): beside an operator's freeze too, which then names the
    // row; written only with the drive's step
    let hold = |_: &mut Bucket, holds: &mut Holds| holds.hold(ReadOnlyWhy::Unpaid);
    change_bucket_with(svc, &f.bucket, UnixSecs::new(now), &with, hold).await?;
    Ok(())
}

/// What the body of `POST /v1/drives/{id}/keys` asks for: `perms` (`rw`, `ro`, or `wo` for a key that
/// only adds; `r` and `w` as short forms, `w` the narrow one of the two that write) and `prefix`,
/// the folder the key is held to (without one the whole drive; a key that only adds gets
/// [`creds::BACKUPS_PREFIX`]).
fn asked_rights(body: &J) -> Result<KeyRights, Response> {
    let bad = |why: &str| Response::error(400, "bad_request", why);
    let perms = match body.get("perms") {
        None => Perms::Rw,
        Some(p) => match p.as_str() {
            Some("rw") => Perms::Rw,
            Some("ro" | "r") => Perms::Ro,
            Some("wo" | "w") => Perms::Wo,
            _ => return Err(bad("perms: rw, ro or wo")),
        },
    };
    let prefix = match body.get("prefix") {
        None | Some(J::Null) => None,
        Some(p) => Some(p.as_str().ok_or_else(|| bad("prefix: a folder as text"))?),
    };
    KeyRights::new(perms, prefix).map_err(bad)
}

/// `GET /v1/drives/{id}/keys`: the drive's long-lived keys that still work, oldest first, for any of
/// its devices. No secret: the server keeps none it could read.
pub async fn list_keys<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let now = now.get();
    let drive = load_drive(svc, id).await?;
    let (_, member) = authenticate_read(svc, id, req, now).await?;
    not_pending(&drive, &member)?;
    let rows = svc
        .dbs
        .ctl
        .query(
            "select id, perms, created_at, expires_at from access_keys where bucket = ? and revoked_at is null and expires_at > ? order by created_at, id",
            args![drive.bucket.clone(), now],
        )
        .await
        .map_err(db_err)?;
    let keys: Vec<J> = rows
        .iter()
        .filter_map(|r| {
            // a row no build wrote grants nothing at the nodes and is not shown as a key
            let rights = KeyRights::parse(&r.str("perms"))?;
            Some(json!({
                "access_key_id": r.str("id"),
                "perms": rights.perms.as_str(),
                "prefix": rights.prefix,
                "created_at": azlin_proto::time::rfc3339(r.i64("created_at")),
                "expires_at": azlin_proto::time::rfc3339(r.i64("expires_at")),
            }))
        })
        .collect();
    Ok(Response::json(200, json!({ "keys": keys })))
}

pub async fn create_key<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let (family, member) = authenticate(svc, id, req, now).await?;
    not_pending(&drive, &member)?;
    crate::ban::not_banned(&drive)?;
    crate::archive::not_locked(&drive)?;
    let body = req.json();
    // what a node reads (RCONTROL17 RC15)
    let rights = asked_rights(&body)?;
    let perms = rights.text();
    // an unpaid drive past its grace reads only (M22), whether or not a refresh or the tick
    // marked it yet: no key that writes
    let read_only = drive.status == "read_only"
        || crate::policy::read_only_due(&drive.status, drive.period_until, now);
    if read_only && rights.perms != Perms::Ro {
        let why = "this drive is read-only until it is paid: only a key that reads (perms ro)";
        // the contract's code for an unpaid drive (K9-12: `drive_read_only` was no code of it,
        // and the apps read it as an unknown one)
        let code = azlin_proto::AzlinError::ReadOnlyUnpaid.as_str();
        return Err(Response::error(403, code, why));
    }
    let held = svc
        .dbs.ctl
        .query(
            "select count(*) as n from access_keys where bucket = ? and revoked_at is null and expires_at > ?",
            args![drive.bucket.clone(), now],
        )
        .await
        .map_err(db_err)?;
    if held.first().map_or(0, |r| r.i64("n")) >= KEYS_MAX {
        let why = format!("a drive holds at most {KEYS_MAX} long-lived keys: revoke one first");
        return Err(Response::error(409, "too_many_keys", why));
    }
    let days = body
        .get("expires_days")
        .and_then(|d| d.as_i64())
        .unwrap_or(365)
        .clamp(1, 366);
    // sealed only to a block row a master signed (RCONTROL17 RC1)
    let pk = verified_block(svc, drive.block_id, now).await?.box_pubkey;
    let akid = format!(
        "{}{}",
        creds::LONG_LIVED_PREFIX,
        azlin_proto::b32(&azlin_proto::random_vec(10)).to_ascii_uppercase()
    );
    let secret = azlin_proto::b64url(&azlin_proto::random_vec(30));
    let sealed = keys::seal_to_b64(&pk, secret.as_bytes())
        .map_err(|e| Response::error(500, "internal", e.to_string()))?;
    let expires_at = now + days * 86_400;
    let master = svc.current_master().await?;
    // signed by the current generation: nodes accept no unsigned key (§4.9)
    let fields = AccessKeyFields {
        id: &akid,
        bucket: &drive.bucket,
        perms: &perms,
        created_at: now,
        expires_at,
        secret_sealed: &sealed,
    };
    let sig = master.sign_access_key(&fields);
    let mut tx = sealed_key_insert(&fields, &sig, drive.block_id, &pk);
    // the asking device still the drive's, the drive not banned (ARCH27 K2-14): a lockdown, a
    // removal or a ban that came after the checks above revoked it, and no key of it is made to
    // outlive that (up to 366 days)
    tx.check(
        Check::Exists(
            "select 1 from drive_tokens t join drives d on d.id = t.drive where t.family = ? and t.revoked_at is null and d.id = ? and d.ban_until is null".into(),
            args![family, id],
        ),
        KEY_ASKER_GONE,
    )
    // the limit counted with the insert: two at once are never both the last one
    .check(
        Check::Exists(
            "select 1 where (select count(*) from access_keys where bucket = ? and revoked_at is null and expires_at > ?) <= ?".into(),
            args![drive.bucket.clone(), now, KEYS_MAX],
        ),
        KEYS_FULL,
    );
    match svc.dbs.ctl.commit(&tx).await {
        Ok(_) => {}
        Err(azlin_proto::hrana::TxError::Refused(why)) if why == KEY_ASKER_GONE => {
            let why = "this device was removed from the drive";
            return Err(Response::error(401, "credentials_revoked", why));
        }
        Err(azlin_proto::hrana::TxError::Refused(why)) if why == KEYS_FULL => {
            let why = format!("a drive holds at most {KEYS_MAX} long-lived keys: revoke one first");
            return Err(Response::error(409, "too_many_keys", why));
        }
        Err(azlin_proto::hrana::TxError::Refused(why)) => {
            return Err(Response::error(503, "try_again", why))
        }
        Err(azlin_proto::hrana::TxError::Failed(e)) => return Err(db_err(e)),
    }
    Ok(Response::json(
        201,
        json!({
            "access_key_id": akid,
            "secret_access_key": secret,
            "perms": rights.perms.as_str(),
            "prefix": rights.prefix,
            "expires_at": azlin_proto::time::rfc3339(expires_at),
        }),
    ))
}

pub async fn revoke_key<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    key: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let (_, member) = authenticate(svc, id, req, now).await?;
    not_pending(&drive, &member)?;
    // a signed revocation (AZLINSEC17 fix 5): nodes keep it even if the row is undone
    let master = svc.current_master().await?;
    let filter = "id = ? and bucket = ?";
    let which = args![key, drive.bucket.clone()];
    let ended = rowsig::revoke_keys(&svc.dbs.ctl, &master, filter, which.clone(), now)
        .await
        .map_err(db_err)?;
    let sql = format!("select id from access_keys where {filter}");
    let known = svc.dbs.ctl.query(&sql, which).await.map_err(db_err)?;
    if known.is_empty() {
        return Err(Response::error(404, "no_such_key", "unknown key"));
    }
    // the addresses of a link are signed for the link, not with its key: they end now too (`links.rs`)
    let link = crate::links::member_of(key);
    // One row for each key: the nodes walk them all. A Stop that was cut off after the key writes it when it is asked again.
    let written = "select drive from revocations where drive = ? and member = ?";
    let is_written = ended == 0
        && svc
            .dbs
            .ctl
            .query(written, args![id, link.clone()])
            .await
            .map_err(db_err)?
            .first()
            .is_some();
    if !is_written {
        let row = revocation(&master, id, Some(link), UnixSecs::<WorkerClock>::new(now));
        svc.dbs.ctl.execute(&row.sql, row.args).await.map_err(db_err)?;
    }
    Ok(Response::json(200, json!({"revoked": key})))
}

/// How long the device that asked for a lockdown may ask again for the grant whose answer it
/// lost, with its token the lockdown revoked and the same idempotency key.
pub const LOCKDOWN_REPEAT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(600);

/// `POST /v1/drives/{id}/lockdown` (§18.7): by a trusted device's token (immediate) or by one of the
/// drive's recovery keys (`{"nonce", "signature", "key_id"?}`, the signature over
/// `lockdown:<drive>:<nonce>`; takes effect after 48 h unless cancelled, D42, D51). Either takes
/// the client's idempotency key: the grant of a lockdown whose answer was lost is answered again.
pub async fn lockdown<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let body = req.json();
    if body.get("signature").is_some() {
        recovery_lockdown(svc, &drive, req, &body, now).await
    } else {
        device_lockdown(svc, &drive, req, now).await
    }
}

/// "Lock down from this device": every other family, key and public link of the drive revoked at
/// once, a new family for the asking device. Everything that may fail before the revocation is
/// checked first; the new family, the revocation and the log are one transaction with the kept
/// answer, so the device that lost the answer asks again with its revoked token and the same key
/// (within [`LOCKDOWN_REPEAT_SECS`]) and gets its grant instead of being locked out itself.
async fn device_lockdown<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    req: &Request,
    now: i64,
) -> ApiResult {
    let id = drive.id.as_str();
    let asking = req.bearer().and_then(family_in).unwrap_or_default();
    let once = Once::of(req, IdempotentScope::Lockdown, &format!("family:{asking}"))?;
    if let Some(kept) = once.kept(svc, now).await? {
        let revoked_at = revoked_asker(svc, id, req, now).await?;
        return device_lockdown_again(svc, drive, &once, kept, revoked_at, now).await;
    }
    // the pending device's token locks nothing down: that would hand it the drive at once
    let caller = authenticate_as(svc, id, req, now, Use::Grant).await?;
    not_pending(drive, &caller.member)?;
    // the answer names the block: checked before anything is written (RCONTROL17 RC5)
    verified_block(svc, drive.block_id, now).await?;
    let master = svc.current_master().await?;
    let member = caller.member.clone();
    let planned = plan_family(&master, id, &member, now);
    // every other family, the one that asked included (it gets the new one) - but not a
    // pending recovery-key lockdown's: the recovery key wins (F12, option 1), so a thief's
    // device lockdown cannot end the owner's recovery; its 48 h and its freeze stay too
    let others = args![id, planned.family.clone()];
    let filter = "drive = ? and family != ? and member != 'recovery-pending'";
    // the shares the drive received: their credentials, minted under their owners' drives, end
    // with its devices' (TESTREVIEW27 shares.rs:409)
    let shares = crate::shares::received_share_revocations(
        &svc.dbs.ctl,
        &master,
        id,
        UnixSecs::<WorkerClock>::new(now),
    )
    .await
    .map_err(db_err)?;
    let mut revoke = vec![
        azlin_proto::private::stmts::lockdown_log(
            id,
            now,
            "lockdown",
            &member,
            Some(&*planned.family),
        ),
        azlin_proto::private::rows::family_revoke(filter, others, now, "lockdown"),
        Stmt::new(
            "update public_links set revoked_at = ? where bucket = ? and revoked_at is null",
            args![now, drive.bucket.clone()],
        ),
        revocation(&master, id, None, UnixSecs::<WorkerClock>::new(now)),
        Stmt::new(
            "update drives set lockdown_at = ?, lockdown_by = ? where id = ?",
            args![now, member.clone(), id],
        ),
    ];
    revoke.extend(shares);
    // only while the asking family is live: a lockdown of another device that came first
    // revoked it, and then this one grants nothing
    let live = Guard::Exists(
        "select 1 from drive_tokens where family = ? and revoked_at is null",
        args![caller.family.clone()],
    );
    let kept = Kept::Family {
        family: planned.family.clone(),
        generation: 0,
        status: 200,
        body: json!({ "member": member }),
    };
    match once
        .commit(svc, planned.stmts, live, revoke, &kept, now)
        .await?
    {
        Committed::Written(_) => {}
        Committed::Repeat(kept) => {
            let revoked_at = revoked_asker(svc, id, req, now).await?;
            return device_lockdown_again(svc, drive, &once, kept, revoked_at, now).await;
        }
        Committed::GuardFailed => {
            let why = "this device was removed from the drive";
            return Err(Response::error(401, "credentials_revoked", why));
        }
    }
    lockdown_follow_ups(svc, drive, now).await?;
    let d = load_drive(svc, id).await?;
    // Issued after the revocation row, so the new device is not cut off by it.
    Ok(Response::json(
        200,
        signup_response(
            svc,
            &d,
            "Azlin Storage",
            &member,
            planned.token.expose(),
            after_revocation(UnixSecs::new(now)),
        )
        .await?,
    ))
}

/// What a device lockdown at `at` writes after its transaction, each step one that changes
/// nothing when done again: the revoked families MAC'd as revoked, the bucket's long-lived keys
/// revoked, the delete pause started.
async fn lockdown_follow_ups<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    at: i64,
) -> Result<(), Response> {
    let master = svc.current_master().await?;
    // the families just revoked, MAC'd as revoked (AZLINSEC17 F25)
    azlin_proto::private::rows::mac_revoked_families(
        &svc.dbs.accounts,
        &master,
        "drive = ?",
        args![drive.id.clone()],
        at,
    )
    .await
    .map_err(db_err)?;
    // the rows nodes act on, signed (AZLINSEC17 fix 5): the keys' revocations and the bucket
    let bucket = args![drive.bucket.clone()];
    rowsig::revoke_keys(&svc.dbs.ctl, &master, "bucket = ?", bucket, at)
        .await
        .map_err(db_err)?;
    // the delete pause, never shorter than a pending recovery lockdown's
    let until = at + LOCKDOWN_DELETE_PAUSE_SECS.to_i64();
    change_bucket(svc, &drive.bucket, UnixSecs::new(at), |b, _| {
        b.lockdown_until = Some(b.lockdown_until.map_or(until, |u| u.max(until)));
    })
    .await
}

/// A device lockdown asked again: its grant checked unused, the writes after the revocation at
/// `revoked_at` done once more, its family rotated and the grant answered.
async fn device_lockdown_again<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    once: &Once,
    kept: Kept,
    revoked_at: i64,
    now: i64,
) -> ApiResult {
    let Kept::Family {
        family,
        generation,
        status,
        body,
    } = kept
    else {
        return Err(Response::error(
            500,
            "internal",
            "a lockdown's answer names no family",
        ));
    };
    let member = body["member"].as_str().unwrap_or("owner").to_string();
    let caller = fresh_grant(svc, &drive.id, &family, generation, now).await?;
    lockdown_follow_ups(svc, drive, revoked_at).await?;
    let d = load_drive(svc, &drive.id).await?;
    // after the first try's revocation row (written at `revoked_at`), and no earlier than a second
    // from now
    let issued_at = (now + 1).max(after_revocation(UnixSecs::new(revoked_at)));
    let answer = signup_response(svc, &d, "Azlin Storage", &member, "", issued_at).await?;
    grant_again(svc, once, &caller, body, status, answer, now).await
}

/// When the device whose token `req` presents asked for a lockdown: that lockdown revoked its
/// family, at most [`LOCKDOWN_REPEAT_SECS`] ago. The token must be the family's own (its current
/// one, or the one before an unused current), and the row one a token master MAC'd - as revoked,
/// or as it was before (the MAC of a revoked row is renewed after the revocation).
async fn revoked_asker<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    req: &Request,
    now: i64,
) -> Result<i64, Response> {
    let unknown = || Response::error(401, "unauthorized", "unknown token");
    let token = req.bearer().ok_or_else(unknown)?;
    let family = family_in(token).ok_or_else(unknown)?;
    let sql = "select * from drive_tokens where family = ? and drive = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![family, drive])
        .await
        .map_err(db_err)?;
    let row = rows.first().ok_or_else(unknown)?;
    let f = rowsig::row_family(&row);
    let mac = row.opt_str("mac");
    let masters = svc.verifying_masters(now).await?;
    let before = FamilyRow {
        revoked_at: None,
        ..f.clone()
    };
    let verified = VerifiedFamily::check(&masters, f.clone(), mac.as_deref()).is_some()
        || VerifiedFamily::check(&masters, before, mac.as_deref()).is_some();
    if !verified {
        return Err(unverified("token", mac.is_none()));
    }
    let h = token_hash(token);
    let same = |a: &str| azlin_proto::ct_eq(a.as_bytes(), h.as_bytes());
    let lost_answer = !f.current_used && f.used_hashes.rsplit(',').next().is_some_and(same);
    if !same(&f.current_hash) && !lost_answer {
        return Err(unknown());
    }
    match f.revoked_at {
        Some(at) if now - at <= LOCKDOWN_REPEAT_SECS.to_i64() => Ok(at),
        _ => Err(Response::error(
            401,
            "credentials_revoked",
            "this device was removed from the drive",
        )),
    }
}

/// A lockdown signed by one of the drive's recovery keys: the drive frozen for writes for 48 h
/// and a `recovery-pending` family made (202), handed the drive when the notice ends; existing
/// devices keep their tokens meanwhile and can cancel. The family, the log and the clock are one
/// transaction with the kept answer: a repeat, signed again over a fresh nonce (a captured
/// request replayed gets nothing, F14), gets the same pending family.
async fn recovery_lockdown<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    req: &Request,
    body: &J,
    now: i64,
) -> ApiResult {
    let id = drive.id.as_str();
    // signed by any of the drive's recovery keys, one a token master MAC'd for it (D51,
    // AZLINSEC17 F25); the log names the key
    let signer = recovery::lockdown_signer(svc, drive, body, now).await?;
    let once = Once::of(
        req,
        IdempotentScope::Lockdown,
        &format!("recovery:{id}:{}", signer.id),
    )?;
    let nonce = body.get("nonce").and_then(|n| n.as_str()).unwrap_or("");
    if let Some(kept) = once.kept(svc, now).await? {
        recovery_nonce_once(svc, id, nonce).await?;
        return recovery_lockdown_again(svc, drive, &once, kept, now).await;
    }
    // One pending at a time: another signed request must not start the owner's 48 h to
    // cancel over again (checked after the signature, so a stranger learns nothing, and after
    // the nonce, so the request that started it, replayed, is a replay like any other).
    if drive.lockdown_pending_until.is_some_and(|u| u > now) {
        recovery_nonce_unused(svc, id, nonce).await?;
        let mut refused = lockdown_pending(drive);
        refused.status = 409;
        return Err(refused);
    }
    recovery_nonce_once(svc, id, nonce).await?;
    let member = format!("recovery:{}", signer.id);
    let master = svc.current_master().await?;
    let planned = plan_family(&master, id, RECOVERY_PENDING, now);
    let until = now + LOCKDOWN_PENDING_SECS.to_i64();
    let mut pending = planned.stmts;
    pending.push(azlin_proto::private::stmts::lockdown_log(
        id,
        now,
        "lockdown_pending",
        &member,
        Some(&*planned.family),
    ));
    // the clock of a pending one stays where it is, also against a request racing this one
    pending.push(Stmt::new("update drives set lockdown_at = ?, lockdown_by = 'recovery', lockdown_pending_until = ? where id = ? and (lockdown_pending_until is null or lockdown_pending_until <= ?)", args![now, until, id, now]));
    let message = format!("drive {id}: recovery-key lockdown pending 48 h");
    let event = azlin_proto::stmts::node_event(0, now, "warn", "lockdown_pending", &message, 1);
    let answer = json!({"pending_until": azlin_proto::time::rfc3339(until), "note": "the recovery code can cancel it within 48 h; the drive is read-only meanwhile"});
    let kept = Kept::Family {
        family: planned.family.clone(),
        generation: 0,
        status: 202,
        body: answer.clone(),
    };
    // the pending family only with its clock: a request racing this one that set it first
    // leaves nothing of this one
    match once
        .commit(svc, pending, Guard::Changed, vec![event], &kept, now)
        .await?
    {
        Committed::Written(_) => {}
        Committed::Repeat(kept) => {
            return recovery_lockdown_again(svc, drive, &once, kept, now).await
        }
        Committed::GuardFailed => {
            let mut refused = lockdown_pending(&load_drive(svc, id).await?);
            refused.status = 409;
            return Err(refused);
        }
    }
    freeze(svc, &drive.bucket, until, UnixSecs::new(now)).await?;
    let mut answer = answer;
    answer["drive_token"] = json!(planned.token.expose());
    Ok(Response::json(202, answer))
}

/// The bucket of a pending recovery lockdown, frozen for writes until `until` (a row nodes act
/// on, signed, AZLINSEC17 fix 5).
async fn freeze<H: HttpPost>(
    svc: &Service<H>,
    bucket: &str,
    until: i64,
    now: UnixSecs<WorkerClock>,
) -> Result<(), Response> {
    let now = now.get();
    change_bucket(svc, bucket, UnixSecs::new(now), |b, holds| {
        holds.hold(ReadOnlyWhy::LockdownPending);
        b.lockdown_until = Some(until);
    })
    .await
}

/// A recovery lockdown asked again: while its notice runs the freeze written once more, then its
/// pending family rotated and answered. After the notice the family is the owner's, and still
/// the one whose answer was lost; a lockdown called off revoked it.
async fn recovery_lockdown_again<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    once: &Once,
    kept: Kept,
    now: i64,
) -> ApiResult {
    let Kept::Family {
        family,
        generation,
        status,
        body,
    } = kept
    else {
        return Err(Response::error(
            500,
            "internal",
            "a lockdown's answer names no family",
        ));
    };
    let caller = fresh_grant(svc, &drive.id, &family, generation, now).await?;
    if let Some(until) = drive.lockdown_pending_until.filter(|u| *u > now) {
        freeze(svc, &drive.bucket, until, UnixSecs::new(now)).await?;
    }
    grant_again(svc, once, &caller, body.clone(), status, body, now).await
}

fn nonce_replayed() -> Response {
    Response::error(409, "nonce_used", "this lockdown request was used before")
}

/// Refuses a recovery-key request whose nonce is malformed or was used before, without noting
/// it; returns the hash [`recovery_nonce_once`] keeps.
async fn recovery_nonce_unused<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    nonce: &str,
) -> Result<String, Response> {
    if !(16..=128).contains(&nonce.len()) {
        let why = "nonce: 16 to 128 characters, new for every request";
        return Err(Response::error(400, "bad_request", why));
    }
    let hash = azlin_proto::hex(&azlin_proto::sha256(format!("{drive}:{nonce}").as_bytes()));
    let sql = "select 1 as used from recovery_nonces where drive = ? and nonce_hash = ?";
    let used = svc
        .dbs
        .accounts
        .query(sql, args![drive, hash.clone()])
        .await
        .map_err(db_err)?;
    if !used.is_empty() {
        return Err(nonce_replayed());
    }
    Ok(hash)
}

/// A recovery-key lockdown's nonce counts once per drive (AZLINSEC17 F14): a captured request,
/// replayed, gets nothing. Only its hash is kept, without a time (D37). 16 to 128 characters.
pub(crate) async fn recovery_nonce_once<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    nonce: &str,
) -> Result<(), Response> {
    let hash = recovery_nonce_unused(svc, drive, nonce).await?;
    let note = "insert into recovery_nonces(drive, nonce_hash) values(?, ?)";
    match svc.dbs.accounts.execute(note, args![drive, hash]).await {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == Some(azlin_proto::hrana::StmtKind::Unique) => Err(nonce_replayed()),
        Err(e) => Err(db_err(e)),
    }
}

/// Why a recovery lockdown's notice cannot end any more: the hand-over or the owner's cancel got
/// there first (REVIEW28 T1-3).
const NOTICE_ENDED: &str = "the lockdown was handed over or called off meanwhile";
/// Why the end of a notice is planned again without the unpaid hold (K2-18).
const PAID_MEANWHILE: &str = "the drive was paid meanwhile";
/// Why a hand-over is planned again: a long-lived key was made after its read.
const KEYS_CHANGED: &str = "the drive's keys changed meanwhile";
/// Why a revocation of token families is planned again: a family was made, or rotated, after its
/// read.
const FAMILIES_CHANGED: &str = "the drive's token families changed meanwhile";

pub async fn lockdown_cancel<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    // F12 (option 1 + C): the recovery code always wins. Only one of the drive's recovery keys
    // calls a recovery-key lockdown off (`lockdown-cancel:<drive>:<nonce>`), never a device's
    // token: a stolen device would keep the drive.
    let what = format!("lockdown-cancel:{id}");
    let signer = recovery::signed_by(svc, &drive, &req.json(), &what, now).await?;
    let member = format!("recovery:{}", signer.id);
    if drive.lockdown_pending_until.is_none() {
        return Err(Response::error(
            409,
            "no_pending_lockdown",
            "no recovery-key lockdown is pending",
        ));
    }
    // One transaction (REVIEW28 T1-3): the claim on the notice's marker first, then the pending
    // family's revocation - MAC'd as revoked in the same statement (AZLINSEC17 F25; MONEY-APPS-13:
    // the MAC was a call after the commit, and a failure or a cut there left it unmade with the
    // marker gone and nothing to redo it) -, the log line and the bucket's hold - the cancel is
    // whole or nothing, and a hand-over that got there first is told apart from a failure. The
    // claim holds until the hand-over commits, not only until the notice's 48 h are over: the
    // cancel of a notice whose tick is late still wins, as the owner expects.
    let pending = "drive = ? and member = 'recovery-pending'";
    let master = svc.current_master().await?;
    let mut with = Tx::new();
    with.cas(
        Stmt::new(
            "update drives set lockdown_pending_until = null, lockdown_at = null, lockdown_by = null where id = ? and lockdown_pending_until is not null",
            args![id],
        ),
        NOTICE_ENDED,
    );
    revoke_families_in(
        svc,
        &master,
        pending,
        args![id],
        now,
        "lockdown_cancelled",
        &mut with,
        FAMILIES_CHANGED,
    )
    .await?;
    with.push(azlin_proto::private::stmts::lockdown_log(
        id,
        now,
        "lockdown_cancelled",
        &member,
        None,
    ));
    let gone = || {
        Response::error(
            409,
            "no_pending_lockdown",
            "the lockdown was handed over or called off meanwhile",
        )
    };
    // the lockdown's freeze ends, and only it: an unpaid period or an operator's freeze holds on
    // (K1-1, §4.9)
    match end_notice(svc, &drive.id, &drive.bucket, now, None, &with).await? {
        rowsig::BucketWrite::Written { .. } => {}
        rowsig::BucketWrite::Refused(why) if why == NOTICE_ENDED => return Err(gone()),
        rowsig::BucketWrite::Refused(why) => return Err(Response::error(503, "try_again", why)),
        // no bucket row to change: the cancel alone
        rowsig::BucketWrite::NoBucket => match svc.dbs.accounts.commit(&with).await {
            Ok(_) => {}
            Err(TxError::Refused(why)) if why == NOTICE_ENDED => return Err(gone()),
            Err(e) => return Err(crate::tx_err(e)),
        },
    }
    Ok(Response::json(200, json!({"cancelled": true})))
}

/// Recovery-key lockdowns past their 48 h: hand each drive over ([`finish_lockdown`]). One drive
/// that cannot be handed over does not hold the others back: its marker stays (nothing of its
/// hand-over was written), so the next tick tries it again, and the first failure is the tick's.
pub async fn finish_pending_lockdowns<H: HttpPost>(
    svc: &Service<H>,
    now: i64,
) -> Result<(), Response> {
    let due = svc.dbs.accounts.query("select id, bucket from drives where lockdown_pending_until is not null and lockdown_pending_until <= ? order by id", args![now]).await.map_err(db_err)?;
    let mut sweep = Sweep::default();
    for r in due.iter() {
        let done = async {
            let (id, bucket) = (
                r.text("id").map_err(row_err)?,
                r.text("bucket").map_err(row_err)?,
            );
            finish_lockdown(svc, &id, &bucket, now).await
        };
        sweep.note("a lockdown's hand-over failed", done.await);
    }
    sweep.end()
}

/// A sweep over drives that goes on after a drive it cannot write (the tick's loops: the unpaid
/// hold, the lock, the ban, the lockdown's hand-over): the first failure is kept for the tick and
/// every one is logged by its code - no drive id, D37. One drive whose bucket row will not change
/// must not leave the drives behind it unlocked, unheld or unbanned (REVIEW28 T1-3; MONEY-APPS-14).
#[derive(Default)]
pub(crate) struct Sweep {
    first: Option<Response>,
}

impl Sweep {
    /// How `what` went for one drive.
    pub(crate) fn note(&mut self, what: &str, done: Result<(), Response>) {
        if let Err(e) = done {
            crate::log_err(&format!("{what}: {}", crate::error_code(&e)));
            self.first.get_or_insert(e);
        }
    }

    /// The sweep's result: its first failure, if there was one.
    pub(crate) fn end(self) -> Result<(), Response> {
        self.first.map_or(Ok(()), Err)
    }
}

/// A recovery-key lockdown past its 48 h: the drive handed over (every other family revoked, the
/// pending one the owner's), its links and long-lived keys revoked, the delete pause started, the
/// lockdown's freeze lifted (its own hold only: an unpaid drive stays read-only, K1-1). The tick
/// does it, and the refresh for its own drive when it comes first.
///
/// All of it is one transaction whose first step claims the notice's marker (REVIEW28 T1-3): the
/// tick, a refresh and a cancel end the notice once between them, a failure writes nothing and
/// leaves the marker for the next try, and done twice it changes nothing more (the second run's
/// claim is refused and it returns `Ok`).
async fn finish_lockdown<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    bucket: &str,
    now: i64,
) -> Result<(), Response> {
    let master = svc.current_master().await?;
    let held = svc.verifying_masters(now).await?;
    let until = now + LOCKDOWN_DELETE_PAUSE_SECS.to_i64();
    for _ in 0..rowsig::CAS_TRIES {
        let mut with = Tx::new();
        // the claim on the marker FIRST: due, and not ended by another finisher or a cancel
        with.cas(
            Stmt::new(
                "update drives set lockdown_pending_until = null where id = ? and lockdown_pending_until is not null and lockdown_pending_until <= ?",
                args![id, now],
            ),
            NOTICE_ENDED,
        );
        // every other family revoked WITH the MAC of its revoked state in the same statement
        // (AZLINSEC17 F25; MONEY-APPS-13: a call after the commit, redone by nothing - the marker
        // was gone - when it failed or the invocation was cut); one made or rotated after this
        // read refuses the transaction and it is planned again
        revoke_families_in(
            svc,
            &master,
            "drive = ? and member != 'recovery-pending'",
            args![id],
            now,
            "lockdown",
            &mut with,
            FAMILIES_CHANGED,
        )
        .await?;
        // the pending device becomes the owner: only a family a token master MAC'd (AZLINSEC17
        // F25), MAC'd again as the owner's
        let sql = "select * from drive_tokens where drive = ? and member = 'recovery-pending' and revoked_at is null";
        let pending = svc
            .dbs
            .accounts
            .query(sql, args![id])
            .await
            .map_err(db_err)?;
        for p in pending.iter() {
            let f = rowsig::row_family(&p);
            let mac = p.opt_str("mac");
            if rowsig::mac_ok(&held, &rowsig::family_msg(&f), mac.as_deref()) {
                with.push(azlin_proto::private::rows::family_hand_over(
                    &master,
                    &f,
                    OWNER_MEMBER,
                ));
            }
        }
        with.extend([
            // the owner of before may have been removed: this one is a device of the drive
            Stmt::new(
                "update drive_members set removed_at = null where drive = ? and member = ?",
                args![id, OWNER_MEMBER],
            ),
            Stmt::new(
                "update public_links set revoked_at = ? where bucket = ? and revoked_at is null",
                args![now, bucket],
            ),
            revocation(&master, id, None, UnixSecs::<WorkerClock>::new(now)),
            azlin_proto::private::stmts::lockdown_log(
                id,
                now,
                "lockdown_completed",
                "recovery",
                None,
            ),
        ]);
        // the shares the drive received: their credentials end with its devices'
        with.extend(
            crate::shares::received_share_revocations(
                &svc.dbs.ctl,
                &master,
                id,
                UnixSecs::<WorkerClock>::new(now),
            )
            .await
            .map_err(db_err)?,
        );
        // the long-lived keys in the same transaction (signed, AZLINSEC17 fix 5: the keys'
        // revocations nodes act on); one made after this read refuses it and it is planned again
        rowsig::revoke_keys_in(
            &svc.dbs.ctl,
            &master,
            "bucket = ?",
            args![bucket],
            now,
            &mut with,
            KEYS_CHANGED,
        )
        .await
        .map_err(db_err)?;
        // the freeze of the notice ends with it, and only it: an unpaid period or an operator's
        // freeze holds on (K1-1)
        match end_notice(svc, id, bucket, now, Some(until), &with).await? {
            rowsig::BucketWrite::Written { .. } => {}
            // another finisher or a cancel got there: nothing more to do
            rowsig::BucketWrite::Refused(why) if why == NOTICE_ENDED => return Ok(()),
            rowsig::BucketWrite::Refused(why) if why == KEYS_CHANGED || why == FAMILIES_CHANGED => {
                continue
            }
            rowsig::BucketWrite::Refused(why) => {
                return Err(Response::error(503, "try_again", why))
            }
            // no bucket row to change: the hand-over alone
            rowsig::BucketWrite::NoBucket => match svc.dbs.accounts.commit(&with).await {
                Ok(_) => {}
                Err(TxError::Refused(why)) if why == NOTICE_ENDED => return Ok(()),
                Err(TxError::Refused(_)) => continue,
                Err(e) => return Err(crate::tx_err(e)),
            },
        }
        return Ok(());
    }
    Err(Response::error(
        503,
        "try_again",
        "the hand-over changed under it; the next tick does it",
    ))
}

/// The revocation of every unrevoked family `filter` selects, each WITH the MAC of its revoked state
/// in the revoking statement itself, as part of the transaction `with` (REVIEW28-delta
/// MONEY-APPS-13), and the check that none is left unrevoked when `with` commits: a family made or
/// rotated after this read refuses `with` with `why` and it is planned again. A revoked row grants
/// nothing whatever its MAC says, but one still holding the MAC of its unrevoked state verifies
/// again when a control-database writer clears `revoked_at` - the MAC covers it - so the revoked
/// state's MAC goes in with the revocation, not in a call after the commit that a failure or a cut
/// invocation leaves undone.
#[allow(clippy::too_many_arguments)]
async fn revoke_families_in<H: HttpPost>(
    svc: &Service<H>,
    master: &MasterKey,
    filter: &str,
    filter_args: Vec<Value>,
    now: i64,
    reason: &str,
    with: &mut Tx,
    why: &str,
) -> Result<(), Response> {
    let unrevoked = format!("from drive_tokens where revoked_at is null and ({filter})");
    let rows = svc
        .dbs
        .accounts
        .query(&format!("select * {unrevoked}"), filter_args.clone())
        .await
        .map_err(db_err)?;
    for r in rows.iter() {
        let f = rowsig::row_family(&r);
        let revoked = FamilyRow {
            revoked_at: Some(now),
            ..f.clone()
        };
        let mac = rowsig::row_mac(master, &rowsig::family_msg(&revoked));
        with.push(Stmt::new(
            "update drive_tokens set revoked_at = ?, revoked_reason = ?, mac = ? where family = ? and current_hash = ? and generation = ? and revoked_at is null",
            args![now, reason, mac, f.family, f.current_hash, f.generation],
        ));
    }
    with.check(
        Check::Absent(format!("select 1 {unrevoked}"), filter_args),
        why,
    );
    Ok(())
}

/// The end of a recovery lockdown's notice in ONE transaction (called off, or handed over): `with`
/// (its statements, the claim on the notice's marker first) and the bucket row that lifts the
/// notice's own hold (K1-1) and sets the delete pause to `pause` (none: ended). A drive that is
/// unpaid (`read_only`) keeps its unpaid hold - also a bucket written before the holds, whose row
/// named the lockdown alone - but only while the drive is still as the transaction finds it (K2-18):
/// a payment between the read and now is read again and planned without it.
///
/// The drive is read here, as its MAC vouches for it (WO-1): a row that does not verify is no
/// payment - the hold stays - and the status a writer set to `active` does not lift it.
async fn end_notice<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    bucket: &str,
    now: i64,
    pause: Option<i64>,
    with: &Tx,
) -> Result<rowsig::BucketWrite, Response> {
    for _ in 0..rowsig::CAS_TRIES {
        let standing = entitlement::standing(svc, id, entitlement::day(now)).await?;
        let mut tx = with.clone();
        if let (true, Some(unchanged)) = (standing.unpaid, standing.unchanged) {
            tx.check(unchanged, PAID_MEANWHILE);
        }
        let hold_unpaid = standing.unpaid;
        let change = move |b: &mut Bucket, holds: &mut Holds| {
            holds.lift(ReadOnlyWhy::LockdownPending);
            if hold_unpaid {
                holds.hold(ReadOnlyWhy::Unpaid);
            }
            b.lockdown_until = pause;
        };
        match change_bucket_with(svc, bucket, UnixSecs::new(now), &tx, change).await? {
            // paid (or changed) meanwhile: the drive is read again
            rowsig::BucketWrite::Refused(why) if standing.unpaid && why == PAID_MEANWHILE => {}
            other => return Ok(other),
        }
    }
    Err(Response::error(
        503,
        "try_again",
        "the drive changed under the end of the notice; try again",
    ))
}

/// How many restores of one drive may be queued or running at once (RCONTROL17 RC17).
pub const RESTORES_AT_ONCE: i64 = 3;
/// The same count as a guard of the queueing transaction, after the new restore is in it:
/// at most [`RESTORES_AT_ONCE`] with the one just queued. The words and the shape are
/// `azlin_proto::restore_status`'s (X-OFFSITE2-1, X-DELTA-OFFSITE5-1); built once, the guard wants a `'static`
/// text.
fn restores_limit_sql() -> &'static str {
    static SQL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SQL.get_or_init(azlin_proto::restore_status::waiting_limit_sql)
        .as_str()
}

/// `POST /v1/drives/{id}/restore {prefix|key, as_of}` (D38): queued for the block's leader, which applies
/// it through Raft; `GET .../restore/{req}` polls the result.
pub async fn restore<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let (family, member) = authenticate(svc, id, req, now).await?;
    not_pending(&drive, &member)?;
    crate::ban::not_banned(&drive)?;
    crate::archive::not_locked(&drive)?;
    let body = req.json();
    let prefix = body
        .get("prefix")
        .or_else(|| body.get("key"))
        .and_then(|p| p.as_str())
        .unwrap_or("")
        .to_string();
    let as_of = match body.get("as_of") {
        Some(J::Number(n)) => n.as_i64().unwrap_or(now),
        Some(J::String(s)) => azlin_proto::time::parse_iso(s)
            .ok_or_else(|| Response::error(400, "bad_request", "as_of must be RFC 3339"))?,
        _ => return Err(Response::error(400, "bad_request", "as_of required")),
    };
    // bounded (RCONTROL17 RC17): a key's length (the one every reader of the table holds a row to), a moment that has
    // been, a few at a time
    let prefix_max = azlin_proto::restore_status::PREFIX_MAX;
    if prefix.len() > prefix_max {
        let why = format!("prefix: at most {prefix_max} bytes");
        return Err(Response::error(400, "bad_request", why));
    }
    // five minutes for the client's clock (the conformance suite restores "as of now")
    if as_of > now + 300 {
        let why = "as_of is in the future: a restore goes back to a moment that has been";
        return Err(Response::error(400, "bad_request", why));
    }
    // the same request again (its answer was lost): queued once
    let once = Once::of(req, IdempotentScope::Restore, &format!("family:{family}"))?;
    if let Some(kept) = once.kept(svc, now).await? {
        return answer_again(svc, id, &once, kept, now).await;
    }
    // The refusal before anything is written: a drive at its limit announces nothing. The limit
    // proper is counted again inside the insert below (REVIEW28 T1-4): restores sent at once under
    // different keys all read the count before one of them wrote. Only the rows this server signed
    // count: a node token can write rows of its own, and an unsigned `queued` one used up the cap of
    // three (X-OFFSITE2-1). The ones read and found unsigned are left out of the guard as well.
    let masters = svc.config().masters();
    // only rows of the shape the token server writes are read, and of each the columns the check needs, bounded in SQL
    // (X-DELTA-OFFSITE5-1, -2): a row with a BLOB id or a megabyte of prefix is no request, fails nothing and counts
    // for nothing
    // two windows (ARCH29 9.11.5, X-DELTA-4RD-3): this verified read counts what waits within the six days a request can run, the SQL guard
    // below only the last hour (the reach)
    let window_from = now - azlin_proto::order::RESTORE_MAX_AGE.to_i64();
    let reach_from = now - azlin_proto::restore_latch::RESTORE_REACH.to_i64();
    let waiting = svc
        .dbs
        .ctl
        .query(
            &azlin_proto::restore_status::waiting_rows_sql(),
            args![
                drive.bucket.clone(),
                window_from,
                azlin_proto::restore_status::WAITING_ROWS_MAX,
                reach_from
            ],
        )
        .await
        .map_err(db_err)?;
    let (mut queued, mut unsigned) = (0i64, Vec::<String>::new());
    for r in waiting.iter() {
        if rowsig::restore_signed(&masters, &r) {
            queued += 1;
        } else if let Ok(key) = azlin_proto::restore_status::key_of(&r) {
            // listed by its KEY, the hex of its id: ASCII whatever the id holds, so a text that is no UTF-8 is in a JSON array as
            // any other (X-DELTA-OFFSITE6-6), and no UPDATE of a node token moves it from one row to another - the `rowid` it was
            // listed by before (X-DELTA-OFFSITE7-1): three junk rows renumbered between this read and the guard put three other
            // rows in the list's places and shut the cap. A row whose key does not read stays in the guard's count
            unsigned.push(key);
        }
    }
    let too_many = || {
        let why = format!("{RESTORES_AT_ONCE} restores of this drive are queued or running; try again when one is done");
        Response::error(429, "too_many_restores", why)
    };
    if queued >= RESTORES_AT_ONCE {
        return Err(too_many());
    }
    let rid = azlin_proto::random_id("r_");
    // signed (AZLINSEC17 fix 5): the leader applies no request a generation did not sign
    let master = svc.current_master().await?;
    // announced before it is queued: the older index the restore brings back is then taken as
    // this restore by every device, not refused as a rollback (V3)
    azlin_proto::announce::announce(
        &svc.dbs.ctl,
        &master,
        &drive.bucket,
        azlin_proto::announce::KIND_POINT_IN_TIME,
        Some(as_of),
        &prefix,
        "device",
        now,
    )
    .await
    .map_err(db_err)?;
    let queue = vec![
        rowsig::restore_insert(&master, &rid, &drive.bucket, &prefix, as_of, now),
        azlin_proto::private::stmts::lockdown_log(
            id,
            now,
            "restore_requested",
            "device",
            Some(&*rid),
        ),
    ];
    let body = json!({"request_id": rid, "status": "queued"});
    let kept = Kept::Answer {
        status: 202,
        body: body.clone(),
    };
    // the limit counted with the insert: the restore just queued is one of the count, so a
    // fourth in a race finds four and is refused whole, with its kept answer
    let limit = Guard::Exists(
        restores_limit_sql(),
        args![
            drive.bucket.clone(),
            reach_from,
            json!(unsigned).to_string(),
            RESTORES_AT_ONCE + 1,
            RESTORES_AT_ONCE
        ],
    );
    match once.commit(svc, queue, limit, vec![], &kept, now).await? {
        Committed::Written(_) => Ok(Response::json(202, body)),
        Committed::Repeat(kept) => answer_again(svc, id, &once, kept, now).await,
        Committed::GuardFailed => Err(too_many()),
    }
}

pub async fn restore_status<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    rid: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = load_drive(svc, id).await?;
    let (_, member) = authenticate_read(svc, id, req, now).await?;
    not_pending(&drive, &member)?;
    // every column bounded, typed and lossless in SQL (a text is the hex of its bytes): a report a node token filled with a
    // megabyte, a BLOB or bytes that are no UTF-8 reads as NULL, no word or a lossy text, so the answer to ONE request cannot
    // fail for the size or the bytes of a column (X-DELTA-OFFSITE5-2, X-DELTA-OFFSITE6-6), and a
    // signed column that is not of its type makes the row unverifiable ([`rowsig::restore_signed`]), not a default
    let r = svc
        .dbs
        .ctl
        .query(
            &azlin_proto::restore_status::poll_sql(),
            args![rid, drive.bucket],
        )
        .await
        .map_err(db_err)?;
    let row = r
        .first()
        .ok_or_else(|| Response::error(404, "not_found", "unknown restore request"))?;
    // The report is a node's to write (Turso grants per table, never per column): a node token that edits a signed column of the request,
    // or its `sig`, made the leader run nothing and this poll say `done` (X-DELTA-NODE5-1), and a word-only edit made it say `done` of a
    // restore nobody ran (X-AR2-A4, X-DELTA-OFFSITE6-1). The row is read only while it still verifies under a generation this server
    // holds - any held one, a retired generation too: this answers what the row is, the leader alone decides what may run - and
    // otherwise the poll says `refused`, the word the drive already reads as an end with a reason, never the stored one. A row that
    // verifies is answered from the FURTHEST VERIFIED REPORT, never from its word (ARCH29 9.11.5, P-C): the poll writes nothing.
    let masters = svc.config().masters();
    let request = azlin_proto::restore_status::Request::of_row(&row)
        .filter(|_| rowsig::restore_signed(&masters, &row));
    let (status, objects, error, done_at) = if let Some(request) = request {
        let a = crate::latch::poll_answer(svc, &masters, &request, &row, UnixSecs::new(now))
            .await
            .map_err(db_err)?;
        (
            a.status.to_string(),
            a.objects,
            a.error,
            a.done_at.map(|d| azlin_proto::time::rfc3339(d.get())),
        )
    } else {
        crate::log_err(&format!(
            "restore {rid}: its row verifies under no token-master generation this server holds (a signed column or the signature was edited, or another writer made it): the poll says refused"
        ));
        (
            azlin_proto::restore_status::RestoreStatus::Refused
                .as_str()
                .to_string(),
            None,
            Some(azlin_proto::restore_status::ALTERED.to_string()),
            None,
        )
    };
    Ok(Response::json(
        200,
        json!({"request_id": rid, "status": status, "objects": objects, "error": error, "done_at": done_at}),
    ))
}

/// The tick's own check of the requests that wait (X-DELTA-OFFSITE5-3): the ones older than an hour whose columns have the
/// shape of a request and that no token master this server holds signed are dropped. A garbage word, `running` or `queued`
/// on a row with a signature's length of text nobody made is what a node token writes to hide a customer's request behind
/// it: the leader reads such a row for six days (it must, a signed request a node edited to `running` still has to run) and
/// nothing cleared it, so one batch outlasted the sweep's budget. SQL cannot tell it from a request; the token server can,
/// the cap and the poll verify with the same masters ([`rowsig::restore_signed`]). A request that verifies is never among
/// them. Read in pages of [`azlin_proto::restore_status::CANDIDATES_ROWS`] by KEY (the hex of the id), at most
/// [`azlin_proto::restore_status::DROP_BATCHES`] a tick (the rest waits for the next tick), the columns bounded in SQL;
/// the problems it returns are what the tick says: the rows dropped, counted.
pub(crate) async fn drop_unverified_restores<H: HttpPost>(
    svc: &Service<H>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Vec<String> {
    use azlin_proto::restore_status as rs;
    let masters = svc.config().masters();
    if masters.is_empty() {
        // nothing to verify with: every row would look forged, and none is dropped
        return vec!["restore_requests: this server holds no token master, so the signatures of the requests that wait cannot be checked and none is dropped".to_string()];
    }
    let (read, drop) = (rs::unverified_candidates_sql(), rs::drop_keys_sql());
    let older_than = now.get() - crate::kept::RESTORES_UNSIGNED_SECS.to_i64();
    // from the empty key: every key has bytes, so it is below them all. The pages and the delete stand on the KEY, a function
    // of the signed id, and on no `rowid`: a node token renumbers a row behind the page that is being read (it was never read
    // in this tick), and one that swaps the numbers of a doomed row and a signed request between the read and the delete made the
    // delete take the request (X-DELTA-OFFSITE7-1)
    let (mut from, mut dropped) = (String::new(), 0u64);
    for _ in 0..rs::DROP_BATCHES {
        let page = match svc.dbs.ctl.query(&read, args![from.as_str(), older_than]).await {
            Ok(page) => page,
            // no table, no request: nothing to drop (the schema gap is the tick's to say)
            Err(e) if e.is_schema_gap() => return Vec::new(),
            Err(e) => {
                return vec![format!(
                    "restore_requests: the requests that wait and may not verify could not be read: {e}"
                )]
            }
        };
        let mut doomed: Vec<String> = Vec::new();
        let mut last = None;
        for r in page.iter() {
            // a row of the shape has a key; one whose key does not read is neither paged past nor dropped
            let Ok(key) = rs::key_of(&r) else {
                last = None;
                continue;
            };
            if !rowsig::restore_signed(&masters, &r) {
                doomed.push(key.clone());
            }
            last = Some(key);
        }
        if !doomed.is_empty() {
            match svc
                .dbs.ctl
                .execute(&drop, args![json!(doomed).to_string()])
                .await
            {
                Ok(n) => dropped += n,
                Err(e) => {
                    return vec![format!(
                        "restore_requests: the requests that wait and do not verify could not be dropped: {e}"
                    )]
                }
            }
        }
        if page.len() < rs::CANDIDATES_ROWS {
            break;
        }
        // the next page starts after the last row of this one (its largest key); a key that does not advance ends the loop
        match last {
            Some(next) if next > from => from = next,
            _ => break,
        }
    }
    if dropped == 0 {
        return Vec::new();
    }
    vec![format!(
        "restore_requests: {dropped} request row(s) that wait carried a signature's length of text that no token master this server holds made (a node token's rows): dropped; a compromised node token writes rows into the table, rotate it"
    )]
}

/// `POST /v1/drives/{id}/read_only {"on"}` (dev only): simulates an unpaid period.
pub async fn set_read_only<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let now = now.get();
    // a dev hook only (AZLINSEC17 F20): on a real server a member would lift the read-only flag of
    // an unpaid period with it (the refresh sets it again, but the bucket row is writable meanwhile)
    if !svc.config().dev {
        return Err(Response::error(404, "not_found", "no such route"));
    }
    let drive = load_drive(svc, id).await?;
    let on = req
        .json()
        .get("on")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let status = if on { "read_only" } else { "active" };
    entitlement::change(svc, entitlement::day(now), id, |f| {
        f.status = status.into();
        true
    })
    .await?;
    // the dev switch simulates an unpaid period
    change_bucket(svc, &drive.bucket, UnixSecs::new(now), |_, holds| {
        holds.set(ReadOnlyWhy::Unpaid, on)
    })
    .await?;
    Ok(Response::json(200, json!({"read_only": on})))
}

/// Opt-in diagnostics (§13.9): counts per day, code, version, OS and block. Never a drive ID or a path.
pub async fn diagnostics<H: HttpPost>(
    svc: &Service<H>,
    _id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let body = req.json();
    let field = |k: &str| {
        body.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    let (code, ver, os, block) = (
        field("code"),
        field("app_version"),
        field("os"),
        field("block"),
    );
    // anonymous by design, so bounded: codes and versions only, and at most
    // DIAGNOSTICS_ROWS_A_DAY rows a day (RCONTROL17 RC9)
    let word = |s: &str, max: usize, extra: &str| {
        s.len() <= max
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extra.contains(c))
    };
    let ok = !code.is_empty()
        && word(&code, 40, "_")
        && word(&ver.to_ascii_lowercase(), 32, "._+-")
        && word(&os.to_ascii_lowercase(), 32, "._-")
        && word(&block, 32, "-");
    if !ok {
        let why = "code: [a-z0-9_] up to 40; app_version, os: up to 32 of [A-Za-z0-9._-]; block: a block name";
        return Err(Response::error(400, "bad_request", why));
    }
    let day = azlin_proto::time::ymd(now);
    svc.dbs.ctl
        .execute(
            "insert into client_error_rollups(day, code, app_version, os, block, count) select ?, ?, ?, ?, ?, 1 where (select count(*) from client_error_rollups where day = ?) < ? on conflict(day, code, app_version, os, block) do update set count = count + 1",
            args![day.clone(), code, ver, os, block, day, DIAGNOSTICS_ROWS_A_DAY],
        )
        .await
        .map_err(db_err)?;
    Ok(Response::json(204, J::Null))
}

/// How many different `(code, version, OS, block)` rows the diagnostics count a day; past it a
/// day counts nothing new (RCONTROL17 RC9).
pub const DIAGNOSTICS_ROWS_A_DAY: i64 = 1000;

pub fn _value(v: Value) -> Value {
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{post, ready, scripted, Row};

    /// Drive `d_x` with token family `f_x` at its third token: `current` its token now, `previous`
    /// the one it rotated from, `older` the one before; MAC'd as the server does.
    fn family_rows(current: &str, previous: &str, older: &str) -> Vec<(&'static str, Vec<Row>)> {
        let master = MasterKey::new(0, [7; 32]);
        let f = FamilyRow {
            family: "f_x".into(),
            drive: "d_x".into(),
            member: "owner".into(),
            current_hash: token_hash(current),
            generation: 2,
            used_hashes: format!("{},{}", token_hash(older), token_hash(previous)),
            created_at: 1_791_000_000,
            last_used_at: Some(1_791_200_000),
            revoked_at: None,
            current_used: true,
        };
        let mac = rowsig::row_mac(&master, &rowsig::family_msg(&f));
        let family: Row = vec![
            ("family", json!(f.family)),
            ("drive", json!(f.drive)),
            ("member", json!(f.member)),
            ("current_hash", json!(f.current_hash)),
            ("generation", json!(f.generation)),
            ("used_hashes", json!(f.used_hashes)),
            ("created_at", json!(f.created_at)),
            ("last_used_at", json!(f.last_used_at)),
            ("revoked_at", json!(null)),
            ("mac", json!(mac)),
        ];
        let drive: Row = vec![
            ("id", json!("d_x")),
            ("bucket", json!("d-x")),
            ("block_id", json!(1)),
            ("tier", json!("100GB")),
            ("quota_bytes", json!(1)),
            ("status", json!("active")),
        ];
        vec![
            ("from drives d", vec![drive]),
            // the reuse's revocation reads the family it revokes, to MAC it as revoked in the
            // revoking statement itself (X-COORD-5); the check after it ("select 1 from ...")
            // must find none unrevoked, so only the read is answered
            (
                "select * from drive_tokens where revoked_at is null",
                vec![family.clone()],
            ),
            ("from drive_tokens where family", vec![family]),
        ]
    }

    fn with_token(method: &str, path: &str, token: &str) -> Request {
        Request {
            method: method.into(),
            headers: vec![("authorization".into(), format!("Bearer {token}"))],
            ..post(path, "")
        }
    }

    fn revoked(seen: &std::sync::Mutex<Vec<String>>) -> bool {
        let seen = seen.lock().unwrap();
        // the revoking update; the drive's info reads each member's revoked_reason too
        seen.iter()
            .any(|s| s.contains("update drive_tokens set revoked_at"))
    }

    #[test]
    fn the_token_a_family_just_rotated_from_still_reads_the_drive_but_never_refreshes_it() {
        let (current, previous, older) = ("dt_f_x.2.c", "dt_f_x.1.b", "dt_f_x.0.a");
        let t = 1_791_255_600;
        // a read (the drive's info) with the token a concurrent refresh just replaced
        let (svc, seen) = scripted(family_rows(current, previous, older));
        let r = ready(svc.handle(with_token("GET", "/v1/drives/d_x", previous), t));
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        assert!(!revoked(&seen), "the previous token on a read");
        // the refresh keeps its reuse detection: the previous token there is a leak
        let (svc, seen) = scripted(family_rows(current, previous, older));
        let refresh = with_token("POST", "/v1/drives/d_x/credentials", previous);
        let r = ready(svc.handle(refresh, t));
        assert_eq!(r.status, 401, "{}", String::from_utf8_lossy(&r.body));
        assert!(revoked(&seen), "the refresh still revokes the family");
        // and a token older than the previous one is a reuse on a read too
        let (svc, seen) = scripted(family_rows(current, previous, older));
        let r = ready(svc.handle(with_token("GET", "/v1/drives/d_x", older), t));
        assert_eq!(r.status, 401, "{}", String::from_utf8_lossy(&r.body));
        assert!(revoked(&seen), "an older token revokes the family");
    }

    fn node_of(id: i64, ipv4: &str) -> Node {
        Node {
            id,
            block_id: 1,
            slot: (id - 1) as u32,
            name: format!("n{id}"),
            sign_pubkey: azlin_proto::b64(&[id as u8; 32]),
            mesh_id: String::new(),
            box_pubkey: String::new(),
            cluster_addr: format!("10.0.0.{id}:7000"),
            public_url: format!("https://n{id}.s3.example"),
            desired_release: None,
            created_at: 0,
            ipv4: Some(ipv4.to_string()),
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        }
    }

    /// A `nodes` row, signed by the test master when `signed`.
    fn node_row(n: &Node, signed: bool) -> Row {
        let master = MasterKey::new(0, [7; 32]);
        let sig = signed.then(|| master.sign_row(&rowsig::node_msg(n, 1)));
        vec![
            ("id", json!(n.id)),
            ("block_id", json!(n.block_id)),
            ("slot", json!(n.slot)),
            ("name", json!(n.name)),
            ("sign_pubkey", json!(n.sign_pubkey)),
            ("box_pubkey", json!(n.box_pubkey)),
            ("cluster_addr", json!(n.cluster_addr)),
            ("public_url", json!(n.public_url)),
            ("desired_release", json!(null)),
            ("created_at", json!(n.created_at)),
            ("ipv4", json!(n.ipv4)),
            ("ipv6", json!(null)),
            ("site", json!(null)),
            ("target", json!(null)),
            ("version", json!(1)),
            ("sig", json!(sig)),
        ]
    }

    /// A `node_status` row as [`node_status_sql`] returns it for a node whose heartbeat the
    /// database took just now: the node's stamp, the database's own (`received_at`) and its clock
    /// at the read (`db_now`) - a node is "heard" by those two, never by its stamp against the
    /// Worker's clock (REVIEW28 X-AR2-C2: a row without them is a node nobody heard).
    fn status_row(id: i64, ready: bool) -> Row {
        vec![
            ("node_id", json!(id)),
            ("release", json!("v1")),
            ("ready", json!(ready as i64)),
            ("reported_at", json!(1_791_255_600)),
            ("received_at", json!(1_791_255_600)),
            ("db_now", json!(1_791_255_600)),
        ]
    }

    /// The `node_config` row of the failover domain, signed when `signed`.
    fn failover_row(domain: &str, signed: bool) -> Row {
        let master = MasterKey::new(0, [7; 32]);
        let sig = signed.then(|| {
            master.sign_row(&rowsig::config_msg(
                azlin_proto::control::FAILOVER_DOMAIN_KEY,
                domain,
                5,
            ))
        });
        vec![
            ("value", json!(domain)),
            ("version", json!(5)),
            ("sig", json!(sig)),
        ]
    }

    fn list(answers: Vec<(&'static str, Vec<Row>)>) -> (Vec<J>, Vec<String>) {
        let (svc, _) = scripted(answers);
        match ready(node_list(&svc, 1, false, 1_791_255_600)) {
            Ok(l) => l,
            Err(e) => panic!("node list: {}", e.status),
        }
    }

    #[test]
    fn with_the_failover_domain_on_every_node_has_its_url_there_and_the_failover_list_ends_with_them(
    ) {
        let (n1, n2) = (node_of(1, "203.0.113.10"), node_of(2, "203.0.113.11"));
        let nodes = vec![node_row(&n1, false), node_row(&n2, false)];
        let statuses = vec![status_row(1, true), status_row(2, true)];
        let (list_on, failover) = list(vec![
            ("from nodes where block_id", nodes.clone()),
            ("from node_status", statuses.clone()),
            (
                "from node_config where key",
                vec![failover_row("azlin-dns-failover.com", false)],
            ),
        ]);
        assert_eq!(
            list_on[0]["failover_url"], "https://n1.azlin-dns-failover.com",
            "{list_on:?}"
        );
        assert_eq!(
            list_on[1]["failover_url"],
            "https://n2.azlin-dns-failover.com"
        );
        assert_eq!(
            failover,
            vec![
                "https://n1.s3.example".to_string(),
                "https://n2.s3.example".to_string(),
                "https://n1.azlin-dns-failover.com".to_string(),
                "https://n2.azlin-dns-failover.com".to_string(),
            ],
            "the primary names first, the failover domain's after them"
        );
        // off (no row, or an empty value): no failover_url, the list as before
        for config in [vec![], vec![failover_row("", false)]] {
            let (list_off, failover) = list(vec![
                ("from nodes where block_id", nodes.clone()),
                ("from node_status", statuses.clone()),
                ("from node_config where key", config),
            ]);
            assert!(list_off[0].get("failover_url").is_none(), "{list_off:?}");
            assert_eq!(failover.len(), 2, "{failover:?}");
        }
    }

    #[test]
    fn every_ready_node_names_its_iroh_address_next_to_its_iroh_id() {
        let (n1, n2) = (node_of(1, "203.0.113.10"), node_of(2, "203.0.113.11"));
        let mut n3 = node_of(3, "203.0.113.12");
        n3.ipv4 = None;
        let (list, _) = list(vec![
            (
                "from nodes where block_id",
                vec![
                    node_row(&n1, false),
                    node_row(&n2, false),
                    node_row(&n3, false),
                ],
            ),
            (
                "from node_status",
                vec![
                    status_row(1, true),
                    status_row(2, false),
                    status_row(3, true),
                ],
            ),
        ]);
        let by_name = |name: &str| {
            list.iter()
                .find(|n| n["name"] == name)
                .cloned()
                .unwrap_or_else(|| panic!("{name} in {list:?}"))
        };
        assert_eq!(
            by_name("n1")["iroh_addrs"],
            json!(["203.0.113.10:7001"]),
            "the node's public IPv4 and the fleet's iroh port"
        );
        assert!(by_name("n1")["iroh_id"].is_string());
        assert_eq!(by_name("n2")["iroh_addrs"], json!([]), "not ready: none");
        assert_eq!(by_name("n3")["iroh_addrs"], json!([]), "no IPv4: none");
    }

    /// The control for the test above: the same node whose row says ready, but whose heartbeat the
    /// database took an hour before its read (the pager's bound is 2 minutes) is not ready and
    /// gets no address a client would dial - what makes the other test's `ready` the database's
    /// word and not the row's.
    #[test]
    fn a_node_the_database_last_heard_an_hour_ago_names_no_iroh_address_whatever_its_row_says() {
        let n1 = node_of(1, "203.0.113.10");
        let mut quiet = status_row(1, true);
        quiet.retain(|(c, _)| !matches!(*c, "received_at" | "reported_at"));
        quiet.push(("received_at", json!(1_791_255_600 - 3_600)));
        quiet.push(("reported_at", json!(1_791_255_600 - 3_600)));
        let (list, _) = list(vec![
            ("from nodes where block_id", vec![node_row(&n1, false)]),
            ("from node_status", vec![quiet]),
        ]);
        assert_eq!(list[0]["ready"], json!(false), "{list:?}");
        assert_eq!(list[0]["iroh_addrs"], json!([]), "{list:?}");
    }

    #[test]
    fn a_failover_domain_no_master_signed_sends_no_client_anywhere_once_generations_exist() {
        let (n1, n2) = (node_of(1, "203.0.113.10"), node_of(2, "203.0.113.11"));
        let gens: Row = vec![("gen", json!(0))];
        let base = |config: Row| {
            vec![
                ("from master_generations", vec![gens.clone()]),
                (
                    "from nodes where block_id",
                    vec![node_row(&n1, true), node_row(&n2, true)],
                ),
                (
                    "from node_status",
                    vec![status_row(1, true), status_row(2, true)],
                ),
                ("from node_config where key", vec![config]),
            ]
        };
        let (planted, failover) = list(base(failover_row("evil.example", false)));
        assert_eq!(planted.len(), 2, "the signed nodes are listed");
        assert!(planted[0].get("failover_url").is_none(), "{planted:?}");
        assert_eq!(failover.len(), 2);
        let (signed, failover) = list(base(failover_row("azlin-dns-failover.com", true)));
        assert_eq!(
            signed[0]["failover_url"],
            "https://n1.azlin-dns-failover.com"
        );
        assert_eq!(failover.len(), 4);
    }

    #[test]
    fn a_recovery_lockdown_request_counts_once() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let pk = azlin_proto::b64(key.verifying_key().as_bytes());
        let master = MasterKey::new(0, [7; 32]);
        let mac = rowsig::row_mac(&master, &rowsig::recovery_msg("d_x", Some(pk.as_str())));
        let drive: Row = vec![
            ("id", json!("d_x")),
            ("bucket", json!("d-x")),
            ("block_id", json!(1)),
            ("tier", json!("100GB")),
            ("quota_bytes", json!(1)),
            ("status", json!("active")),
            ("recovery_pubkey", json!(pk)),
            ("recovery_mac", json!(mac)),
        ];
        let used: Row = vec![("used", json!(1))];
        let (svc, seen) = scripted(vec![
            ("from drives d", vec![drive]),
            ("from recovery_nonces", vec![used]),
        ]);
        let nonce = "replayed-0123456789abcdef";
        let sig = keys::ed::sign_b64(&key, format!("lockdown:d_x:{nonce}").as_bytes());
        let body = json!({"nonce": nonce, "signature": sig}).to_string();
        let req = post("/v1/drives/d_x/lockdown", &body);
        let r = ready(lockdown(&svc, "d_x", &req, 1_791_255_600));
        let seen = seen.lock().unwrap().clone();
        assert_eq!(r.err().map(|e| e.status), Some(409), "{seen:#?}");
        let family = seen.iter().any(|s| s.contains("insert into drive_tokens"));
        assert!(!family, "no pending device for a replay: {seen:#?}");
    }
}

#[cfg(test)]
#[path = "tests/pending_tests.rs"]
pub(crate) mod pending_tests;

#[cfg(test)]
#[path = "tests/entitlement_tests.rs"]
pub(crate) mod entitlement_tests;

#[cfg(test)]
#[path = "tests/refresh_tests.rs"]
mod refresh_tests;

#[cfg(test)]
#[path = "tests/announce_tests.rs"]
mod announce_tests;

#[cfg(test)]
#[path = "tests/unpaid_tests.rs"]
mod unpaid_tests;
