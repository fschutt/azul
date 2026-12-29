//! Shared folders (S14): a drive shares a prefix of its bucket with another drive, read only or
//! read-write with a cap. The grantee accepts it, which takes the cap from its own quota (its
//! bucket's quota row shrinks by it), so what its devices write into the folder is paid for by
//! the grantee and never fills the owner's quota: the nodes charge every write through the share
//! to it and refuse one past the cap. Revoking (the owner) or leaving (the grantee) ends the
//! share's credentials at once and gives the cap back; what the grantee wrote stays in the
//! owner's folder and counts as the owner's from then on.
//!
//! ```text
//!   POST   /v1/drives/{owner}/shares {"prefix", "grantee", "perms", "cap_bytes"}   201 {"share"}
//!   GET    /v1/drives/{id}/shares                            {"given": [...], "received": [...]}
//!   POST   /v1/drives/{grantee}/shares/{sid}/accept                                 {"share"}
//!   DELETE /v1/drives/{id}/shares/{sid}         the owner revokes, the grantee leaves  {"share"}
//!   POST   /v1/drives/{grantee}/shares/{sid}/credentials            {"location", "credentials"}
//! ```
//!
//! A share's credentials are the owner's drive and bucket, the folder's prefix and the member
//! `share:<sid>`, so the owner's block finds their revocation; the grant row is signed, so a
//! database writer can neither make one nor undo a revocation.

use azlin_proto::control::{ShareGrant, SHARE_MEMBER_PREFIX};
use azlin_proto::creds::{self, Perms};
use azlin_proto::hrana::{Check, Tx, TxError};
use azlin_proto::outcome::Read;
use azlin_proto::rowsig::ShareWrite;
use azlin_proto::{args, rowsig};
use serde_json::{json, Value as J};

use crate::drives::{self, Drive};
use crate::{db_err, ApiResult, Request, Response, Service};
use azlin_proto::hrana::HttpPost;
use azlin_proto::units::{UnixSecs, WorkerClock};

/// Why the end of a share is refused: it was ended meanwhile (REVIEW28 T1-5).
const SHARE_ENDED: &str = "the share was ended meanwhile";
/// Why an accept is refused: the share was accepted or ended meanwhile.
const SHARE_TAKEN: &str = "the share was accepted or ended meanwhile";
/// Why an accept is refused: the share's cap does not fit what is left of the grantee's quota.
const QUOTA_TOO_SMALL: &str = "the share does not fit what is left of the drive's quota";
/// Why a share is refused: the owner gives [`SHARES_MAX`] shares with it (REVIEW28 T1-4).
const SHARES_FULL: &str = "the drive gives as many shares as it may";

/// Shares one drive gives or receives at most.
pub const SHARES_MAX: i64 = 64;
/// The longest shared prefix (an S3 key is at most 1024 bytes).
pub const PREFIX_MAX: usize = 1024;
/// The largest cap one share takes (100 TB): a guard against a typo, not a plan's size.
pub const CAP_MAX: i64 = 100_000_000_000_000;

/// A prefix a share may name: a folder (ends in `/`), not the engine's own bookkeeping, one line.
pub fn prefix_ok(prefix: &str) -> Result<(), String> {
    if prefix.is_empty() || !prefix.ends_with('/') {
        return Err("a shared prefix is a folder: it ends in /".into());
    }
    if prefix.len() > PREFIX_MAX {
        return Err(format!("a shared prefix is at most {PREFIX_MAX} bytes"));
    }
    if prefix.starts_with('/') || prefix.split('/').any(|s| s == "..") {
        return Err("a shared prefix is relative and never climbs".into());
    }
    if prefix.starts_with(".azlin/") {
        return Err("the drive's own .azlin folder is never shared".into());
    }
    if prefix.chars().any(char::is_control) {
        return Err("a shared prefix has no control characters".into());
    }
    Ok(())
}

/// The cap an accepted share leaves on the grantee's quota: its own quota less every live
/// read-write share it took; at least 1 byte, since 0 means no quota at all.
pub fn quota_left(quota: i64, caps: i64) -> i64 {
    quota.saturating_sub(caps.max(0)).max(1)
}

/// A share as a drive's devices see it.
pub fn share_json(g: &ShareGrant) -> J {
    let at = |t: Option<i64>| t.map(azlin_proto::time::rfc3339);
    json!({
        "id": g.id,
        "owner": g.owner_drive,
        "grantee": g.grantee_drive,
        "bucket": g.bucket,
        "prefix": g.prefix,
        "perms": g.perms,
        "cap_bytes": g.cap_bytes,
        "created_at": azlin_proto::time::rfc3339(g.created_at),
        "accepted_at": at(g.accepted_at),
        "revoked_at": at(g.revoked_at),
    })
}

fn bad(why: impl Into<String>) -> Response {
    Response::error(400, "bad_request", why.into())
}

/// The drive may give or take shares now: not pending a recovery hand-over, not banned, not
/// locked.
fn may_share(drive: &Drive, member: &str) -> Result<(), Response> {
    drives::not_pending(drive, member)?;
    crate::ban::not_banned(drive)?;
    crate::archive::not_locked(drive)
}

/// The other drive of a share (its owner or its grantee), read for what a share needs of it:
/// its bucket and block, its quota, whether it writes. Its bucket is its own by name, as for
/// every drive the token server serves.
async fn peer_drive<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<Drive, Response> {
    // the drive in its own database (A5, as A3); the bucket's block and the rollout's knob follow in one control request
    let sql = "select d.id, d.bucket, d.tier, d.quota_bytes, d.status, d.period_until, d.version, d.mac, d.ban_reason, d.ban_until, d.ban_mac from drives d where d.id = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![id])
        .await
        .map_err(db_err)?;
    let row = rows
        .first()
        .ok_or_else(|| Response::error(404, "no_such_drive", "unknown drive"))?;
    let bucket = row.text("bucket").map_err(crate::row_err)?;
    if azlin_proto::control::drive_bucket(id).as_deref() != Some(bucket.as_str()) {
        crate::log_err(&format!(
            "drive {id}: its row names bucket {bucket:?}, not its own; refused"
        ));
        return Err(Response::error(
            500,
            "internal",
            "the drive's record is inconsistent",
        ));
    }
    // the entitlement only as its MAC vouches for it (WO-1): a peer's far `period_until` or `active`
    // status a writer set decides nothing here either
    let facts = drives::entitlement::ctl_facts(svc, &bucket).await?;
    let entitled = drives::entitlement::verified(svc, &row, facts.knob, id)?;
    // a retired drive is gone, as its MAC vouches for; the unsigned `deleted_at` says nothing (X-DELTA-SCHEMA-MONEY2-2)
    if entitled.fields.status == "retired" {
        return Err(Response::error(404, "no_such_drive", "unknown drive"));
    }
    Ok(Drive {
        id: row.text("id").map_err(crate::row_err)?,
        bucket,
        // a drive with no bucket row has no block: an error, not block 0 (REVIEW28 X-AR3-N7)
        block_id: facts.block_id.ok_or_else(|| {
            crate::log_err(&format!(
                "drive {id}: its bucket has no block (no bucket row): a record of the account database does not read"
            ));
            Response::error(500, "internal", "a record of the account database does not read")
        })?,
        tier: row.text("tier").map_err(crate::row_err)?,
        quota_bytes: row.int("quota_bytes").map_err(crate::row_err)?,
        status: row.text("status").map_err(crate::row_err)?,
        recovery_pubkey: None,
        recovery_mac: None,
        period_until: row.opt_i64("period_until"),
        lockdown_pending_until: None,
        ban: crate::ban::ban_of(&row, id, &svc.config().masters()),
        recovery_keys: entitled.fields.recovery_keys,
        version: entitled.version,
        mac: entitled.mac,
    })
}

/// Grant `sid` as the database has it.
async fn load_grant<H: HttpPost>(svc: &Service<H>, sid: &str) -> Result<ShareGrant, Response> {
    let rows = svc
        .dbs
        .ctl
        .query("select * from share_grants where id = ?", args![sid])
        .await
        .map_err(db_err)?;
    rows.first()
        .map(azlin_proto::control::rows::row_share_grant)
        .ok_or_else(|| Response::error(404, "no_such_share", "unknown share"))
}

/// Sets the grantee's bucket quota to its own quota less the caps of the read-write shares it
/// holds now (a nodes' row, signed).
async fn reserve<H: HttpPost>(
    svc: &Service<H>,
    grantee: &Drive,
    now: UnixSecs<WorkerClock>,
) -> Result<(), Response> {
    let now = now.get();
    let sql = "select coalesce(sum(cap_bytes), 0) as caps from share_grants where grantee_drive = ? and perms = 'rw' and accepted_at is not null and revoked_at is null";
    let rows = svc
        .dbs
        .ctl
        .query(sql, args![grantee.id.clone()])
        .await
        .map_err(db_err)?;
    let caps = rows.first().map_or(0, |r| r.i64("caps"));
    let left = quota_left(grantee.quota_bytes, caps);
    drives::change_bucket(svc, &grantee.bucket, UnixSecs::new(now), |b, _| {
        b.quota_bytes = azlin_proto::units::ByteSize::from_i64(left).unwrap_or_default()
    })
    .await
}

/// `POST /v1/drives/{owner}/shares`: the owner shares a folder of its bucket with another drive.
pub async fn create<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let owner = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate(svc, id, req, now).await?;
    may_share(&owner, &member)?;
    if owner.status == "read_only" {
        let why = "a read-only drive gives no new shares";
        // a drive's `read_only` status is the unpaid one: the contract's code (K9-12)
        let code = azlin_proto::AzlinError::ReadOnlyUnpaid.as_str();
        return Err(Response::error(403, code, why));
    }
    let body = req.json();
    let prefix = body
        .get("prefix")
        .and_then(|p| p.as_str())
        .unwrap_or("")
        .to_string();
    prefix_ok(&prefix).map_err(bad)?;
    let grantee_id = body
        .get("grantee")
        .and_then(|g| g.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if grantee_id == id {
        return Err(bad("a drive does not share with itself"));
    }
    let grantee = peer_drive(svc, &grantee_id).await?;
    let perms = body.get("perms").and_then(|p| p.as_str()).unwrap_or("ro");
    // a share reads, or reads and writes: a right that only adds is a server's key's (`create_key`)
    let perms = Perms::parse(perms)
        .filter(|p| !p.only_adds())
        .ok_or_else(|| bad("perms: ro or rw"))?;
    let cap = body.get("cap_bytes").and_then(|c| c.as_i64()).unwrap_or(0);
    if perms.can_write() && !(1..=CAP_MAX).contains(&cap) {
        return Err(bad(format!(
            "a read-write share needs cap_bytes from 1 to {CAP_MAX}"
        )));
    }
    let g = ShareGrant {
        id: azlin_proto::random_id("s_"),
        bucket: owner.bucket.clone(),
        prefix,
        owner_drive: owner.id.clone(),
        grantee_drive: grantee.id.clone(),
        perms: perms.as_str().to_string(),
        cap_bytes: azlin_proto::units::ByteSize::from_i64(if perms.can_write() { cap } else { 0 })
            .unwrap_or_default(),
        created_at: now,
        accepted_at: None,
        revoked_at: None,
    };
    let master = svc.current_master().await?;
    let detail = format!("{} {} to {}", g.perms, g.prefix, g.grantee_drive);
    // the grant, its log line and the limit are ONE transaction (REVIEW28 T1-4, X-AR1-12): the
    // limit is counted with the insert - the grant just written is one of the count - so requests
    // at once never make one share too many, and a failure leaves neither the grant nor its line
    let mut tx = Tx::new();
    tx.push(rowsig::share_grant_insert(&master, &g))
        .push(azlin_proto::private::stmts::lockdown_log(
            id,
            now,
            "share_created",
            &member,
            Some(&*detail),
        ))
        .check(
            Check::Exists(
                "select 1 where (select count(*) from share_grants where owner_drive = ? and revoked_at is null) <= ?".into(),
                args![id, SHARES_MAX],
            ),
            SHARES_FULL,
        );
    match svc.dbs.ctl.commit(&tx).await {
        Ok(_) => {}
        Err(TxError::Refused(why)) if why == SHARES_FULL => {
            let why = format!("a drive gives at most {SHARES_MAX} shares: revoke one first");
            return Err(Response::error(409, "too_many_shares", why));
        }
        Err(e) => return Err(crate::tx_err(e)),
    }
    Ok(Response::json(201, json!({ "share": share_json(&g) })))
}

/// `GET /v1/drives/{id}/shares`: the shares the drive gave and the ones it received.
pub async fn list<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate_read(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    let sql = "select * from share_grants where owner_drive = ? or grantee_drive = ? order by created_at limit 256";
    // a list for display: a database without the table has no shares to show (it is behind the
    // code, which the tick says); any other failure is a failure
    let rows = match azlin_proto::hrana::optional_table(svc.dbs.ctl.query(sql, args![id, id]).await)
    {
        Read::Found(r) => r,
        Read::Absent => azlin_proto::hrana::Rows::default(),
        Read::Failed(why) => return Err(crate::read_err(&why)),
    };
    let all: Vec<ShareGrant> = rows
        .iter()
        .map(azlin_proto::control::rows::row_share_grant)
        .collect();
    let given: Vec<J> = all
        .iter()
        .filter(|g| g.owner_drive == id)
        .map(share_json)
        .collect();
    let received: Vec<J> = all
        .iter()
        .filter(|g| g.grantee_drive == id)
        .map(share_json)
        .collect();
    Ok(Response::json(
        200,
        json!({ "given": given, "received": received }),
    ))
}

/// `POST /v1/drives/{grantee}/shares/{sid}/accept`: the grantee takes the share; a read-write
/// one's cap comes off its own quota.
pub async fn accept<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    sid: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let grantee = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate(svc, id, req, now).await?;
    may_share(&grantee, &member)?;
    let g = load_grant(svc, sid).await?;
    if g.grantee_drive != id {
        return Err(Response::error(404, "no_such_share", "unknown share"));
    }
    if g.revoked_at.is_some() {
        return Err(Response::error(
            409,
            "share_revoked",
            "this share was revoked",
        ));
    }
    if g.accepted_at.is_some() {
        // taken before (a repeat of this request, whose first try may have failed after the
        // grant's write): the reservation is done again - a pure recompute - so it is whole
        // (REVIEW28 T1-5)
        reserve(svc, &grantee, UnixSecs::new(now)).await?;
        return Ok(Response::json(200, json!({ "share": share_json(&g) })));
    }
    let too_small = || {
        let why = format!(
            "the share's {} bytes do not fit what is left of this drive's quota",
            g.cap_bytes.get()
        );
        Response::error(409, "quota_too_small", why)
    };
    if g.perms == "rw" {
        let sql = "select coalesce(sum(cap_bytes), 0) as caps from share_grants where grantee_drive = ? and perms = 'rw' and accepted_at is not null and revoked_at is null";
        let rows = svc.dbs.ctl.query(sql, args![id]).await.map_err(db_err)?;
        let caps = rows.first().map_or(0, |r| r.i64("caps"));
        if caps.saturating_add(g.cap_bytes.to_i64()) >= grantee.quota_bytes {
            return Err(too_small());
        }
    }
    let keys = svc.signer(UnixSecs::new(now)).await?;
    // the grant, its log line and the checks they depend on are one transaction: not accepted or
    // ended meanwhile, and - the read above repeated where it counts - the cap still fits (two
    // accepts at once both fitted before)
    let detail = format!("{} {} from {}", g.perms, g.prefix, g.owner_drive);
    let mut with = Tx::new();
    with.check(
        Check::Exists(
            "select 1 from share_grants where id = ? and accepted_at is null and revoked_at is null"
                .into(),
            args![sid],
        ),
        SHARE_TAKEN,
    );
    if g.perms == "rw" {
        let fits = "select 1 where (select coalesce(sum(cap_bytes), 0) from share_grants where grantee_drive = ? and perms = 'rw' and accepted_at is not null and revoked_at is null) + ? < ?";
        with.check(
            Check::Exists(
                fits.into(),
                args![id, g.cap_bytes.to_i64(), grantee.quota_bytes],
            ),
            QUOTA_TOO_SMALL,
        );
    }
    with.push(azlin_proto::private::stmts::lockdown_log(
        id,
        now,
        "share_accepted",
        &member,
        Some(&*detail),
    ));
    let accept = |x: &mut ShareGrant| {
        if x.accepted_at.is_none() && x.revoked_at.is_none() {
            x.accepted_at = Some(now);
        }
    };
    let taken =
        match rowsig::update_share_grant_with(&svc.dbs.ctl, keys.signer(), sid, &with, accept)
            .await
            .map_err(db_err)?
        {
            ShareWrite::Written(taken) => taken,
            // accepted meanwhile by the other device of this drive, or ended
            ShareWrite::Refused(why) if why == SHARE_TAKEN => {
                let now_g = load_grant(svc, sid).await?;
                if now_g.revoked_at.is_some() {
                    return Err(Response::error(
                        409,
                        "share_revoked",
                        "this share was revoked",
                    ));
                }
                now_g
            }
            ShareWrite::Refused(why) if why == QUOTA_TOO_SMALL => return Err(too_small()),
            ShareWrite::Refused(why) => return Err(Response::error(503, "try_again", why)),
            ShareWrite::NoShare => {
                return Err(Response::error(404, "no_such_share", "unknown share"))
            }
        };
    reserve(svc, &grantee, UnixSecs::new(now)).await?;
    Ok(Response::json(200, json!({ "share": share_json(&taken) })))
}

/// `DELETE /v1/drives/{id}/shares/{sid}`: the owner revokes the share, or the grantee leaves it.
/// Its credentials end at once (a signed revocation of member `share:<sid>` on the owner's
/// drive), and the grantee's cap is given back.
pub async fn end<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    sid: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    let g = load_grant(svc, sid).await?;
    let action = if g.owner_drive == id {
        "share_revoked"
    } else if g.grantee_drive == id {
        "share_left"
    } else {
        return Err(Response::error(404, "no_such_share", "unknown share"));
    };
    // Already ended (the other side's end, or a repeat of this request whose first try failed after
    // the grant's write): the grantee's cap is given back all the same below - a pure recompute -
    // so the end is whole (REVIEW28 T1-5).
    let ended = if g.revoked_at.is_some() {
        g
    } else {
        let keys = svc.signer(UnixSecs::new(now)).await?;
        let master = keys.master.clone();
        // the grant's end, the signed revocation of the share's credentials and the two log lines
        // are one transaction: a failure in any leaves nothing, and a second end at once writes
        // no second revocation or line
        let detail = format!("{} {}", g.prefix, g.id);
        let share_member = format!("{SHARE_MEMBER_PREFIX}{sid}");
        let mut with = Tx::new();
        with.check(
            Check::Exists(
                "select 1 from share_grants where id = ? and revoked_at is null".into(),
                args![sid],
            ),
            SHARE_ENDED,
        )
        .push(drives::revocation(
            &master,
            &g.owner_drive,
            Some(share_member),
            azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(now),
        ))
        .push(azlin_proto::private::stmts::lockdown_log(
            &g.owner_drive,
            now,
            action,
            &member,
            Some(&*detail),
        ))
        .push(azlin_proto::private::stmts::lockdown_log(
            &g.grantee_drive,
            now,
            action,
            &member,
            Some(&*detail),
        ));
        let end = |x: &mut ShareGrant| {
            if x.revoked_at.is_none() {
                x.revoked_at = Some(now);
            }
        };
        match rowsig::update_share_grant_with(&svc.dbs.ctl, keys.signer(), sid, &with, end)
            .await
            .map_err(db_err)?
        {
            ShareWrite::Written(ended) => ended,
            // ended meanwhile (by the other side, or by this request twice at once): the grant
            // as it is now
            ShareWrite::Refused(why) if why == SHARE_ENDED => load_grant(svc, sid).await?,
            ShareWrite::Refused(why) => return Err(Response::error(503, "try_again", why)),
            ShareWrite::NoShare => {
                return Err(Response::error(404, "no_such_share", "unknown share"))
            }
        }
    };
    if ended.accepted_at.is_some() {
        // the grantee's cap comes back to it, whichever side ended the share
        let grantee = if ended.grantee_drive == id {
            drive.clone()
        } else {
            peer_drive(svc, &ended.grantee_drive).await?
        };
        reserve(svc, &grantee, UnixSecs::new(now)).await?;
    }
    Ok(Response::json(200, json!({ "share": share_json(&ended) })))
}

/// `POST /v1/drives/{grantee}/shares/{sid}/credentials`: credentials for the shared folder,
/// read-only when the share is, or while the grantee's own drive is read-only or banned.
pub async fn credentials<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    sid: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let grantee = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate_read(svc, id, req, now).await?;
    drives::not_pending(&grantee, &member)?;
    let g = load_grant(svc, sid).await?;
    if g.grantee_drive != id || !g.live() {
        let why = "no such share, not accepted yet, or revoked";
        return Err(Response::error(403, "share_not_live", why));
    }
    let owner = peer_drive(svc, &g.owner_drive).await?;
    // the owner's drive banned past its grace: nothing of it is served any more
    if let Some(b) = owner.ban.as_ref().filter(|b| b.locked(now)) {
        return Err(crate::ban::drive_banned(b));
    }
    let block = drives::verified_block(svc, owner.block_id, now).await?;
    let grantee_writes = grantee.status != "read_only" && grantee.ban.is_none();
    let perms = if g.perms == "rw" && grantee_writes {
        Perms::Rw
    } else {
        Perms::Ro
    };
    let principal = creds::new_principal(
        owner.block_id as u32,
        now,
        &owner.id,
        &g.bucket,
        perms,
        Some(g.prefix.clone()),
        Some(format!("{SHARE_MEMBER_PREFIX}{sid}")),
    );
    let master = svc.current_master().await?;
    let c = master.issue(principal);
    Ok(Response::json(
        200,
        json!({
            "share": share_json(&g),
            "location": {"kind": "s3", "endpoint": block.endpoint, "region": "us-east-1", "bucket": g.bucket, "prefix": g.prefix, "path_style": true},
            "credentials": {"access_key_id": c.access_key_id, "secret_access_key": c.secret_access_key.expose(), "session_token": c.session_token.expose(), "expires_at": azlin_proto::time::rfc3339(c.expires_at)},
        }),
    ))
}

/// The revocations that cut the share credentials drive `grantee` holds: one of member
/// `share:<sid>` on its owner's drive for every live share it received. A drive revoked, banned
/// or locked down loses its devices' credentials; its shares' are minted under the owner's drive
/// (the owner's block keeps the revocations), so without these they went on for their 12 h
/// (TESTREVIEW27 shares.rs:409). The share itself stays: a device the drive trusts again mints
/// new ones.
pub async fn received_share_revocations<H: HttpPost, C: azlin_proto::units::Clock>(
    db: &azlin_proto::hrana::Client<H>,
    master: &azlin_proto::master::MasterKey,
    grantee: &str,
    now: azlin_proto::units::UnixSecs<C>,
) -> Result<Vec<azlin_proto::hrana::Stmt>, azlin_proto::hrana::HranaError> {
    let sql = "select id, owner_drive from share_grants where grantee_drive = ? and accepted_at is not null and revoked_at is null";
    // no table, no share was ever made: nothing to revoke (the schema gap is the tick's to say)
    let rows = match azlin_proto::hrana::optional_table(db.query(sql, args![grantee]).await) {
        Read::Found(r) => r,
        Read::Absent => azlin_proto::hrana::Rows::default(),
        Read::Failed(why) => return Err(azlin_proto::hrana::HranaError::Protocol(why)),
    };
    Ok(rows
        .iter()
        .map(|r| {
            let member = format!("{SHARE_MEMBER_PREFIX}{}", r.str("id"));
            drives::revocation(master, &r.str("owner_drive"), Some(member), now)
        })
        .collect())
}

#[cfg(test)]
#[path = "tests/share_tests.rs"]
mod share_tests;
