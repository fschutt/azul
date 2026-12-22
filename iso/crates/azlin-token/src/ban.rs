//! Abuse: a drive banned with a grace period (CONTRACT ban v1). `azctl drives ban` writes the
//! ban (its reason, the end of its grace, MAC'd by a token master) with [`ban_drive`]; the token
//! server then answers every refresh with read-only credentials that end with the grace at the
//! latest, names the ban in the drive's status, refuses new members, keys and restores, and once
//! the grace is over gives no credentials at all; its tick marks the bucket deleted then, so the
//! cancelled drives' rule purges it 30 days later (D48). A ban whose MAC does not
//! verify is no ban: a database writer can neither ban a drive nor change a ban.

use azlin_proto::control::{Bucket, Holds};
use azlin_proto::hrana::{Check, Client, HranaError, HttpPost, Row, Stmt, StmtKind, Tx};
use azlin_proto::master::MasterKey;
use azlin_proto::{args, rowsig};
use serde_json::{json, Value as J};

use azlin_proto::units::{Clock, UnixSecs, WorkerClock};

use crate::drives::{self, Drive};
use crate::{db_err, log_err, ApiResult, Request, Response, Service};

/// The longest reason, in characters (the app shows it: "due to <reason>, your account has been
/// banned, but you have <n> hours to migrate your stuff").
pub const REASON_MAX_CHARS: usize = 300;
/// The longest grace, in hours.
pub const MAX_GRACE_HOURS: i64 = 30 * 24;
/// A banned drive's credentials last at most this long (and never past the grace): a link
/// presigned with them during the grace dies within the hour.
pub const CRED_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);
/// What the reason of a link block a ban makes starts with (an unban lifts these only).
pub const LINK_BLOCK_PREFIX: &str = "ban: ";

/// A drive's ban, its MAC verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ban {
    pub reason: String,
    /// The end of the grace (unix seconds): reads until then, nothing after.
    pub until: i64,
}

impl Ban {
    /// Whether the grace is over.
    pub fn locked(&self, now: i64) -> bool {
        now >= self.until
    }
}

/// The ban of drive `drive` in its row (`ban_reason`, `ban_until`, `ban_mac`), when a master of
/// `held` MAC'd it.
pub fn ban_of(row: &Row<'_>, drive: &str, held: &[MasterKey]) -> Option<Ban> {
    let until = row.opt_i64("ban_until")?;
    let reason = row.opt_str("ban_reason").unwrap_or_default();
    let mac = row.opt_str("ban_mac");
    let msg = rowsig::ban_msg(drive, &reason, until);
    if !rowsig::mac_ok(held, &msg, mac.as_deref()) {
        log_err(&format!(
            "drive {drive}: a ban without a valid MAC is ignored"
        ));
        return None;
    }
    Some(Ban { reason, until })
}

/// What a banned drive's answers carry: `status: "banned"`, `ban_reason`, `ban_until`.
pub(crate) fn add_fields(out: &mut J, ban: &Ban) {
    out["status"] = json!("banned");
    out["ban_reason"] = json!(ban.reason);
    out["ban_until"] = json!(azlin_proto::time::rfc3339(ban.until));
}

/// 403 `drive_banned`: a write of a banned drive, or its refresh once the grace is over.
pub fn drive_banned(ban: &Ban) -> Response {
    let mut out = json!({
        "error": "drive_banned",
        "message": format!("due to {}, this drive is banned", ban.reason),
    });
    add_fields(&mut out, ban);
    Response::json(403, out)
}

/// Refuses a write of a banned drive with [`drive_banned`] (new members, long-lived keys,
/// restores: during the grace the drive only reads).
pub(crate) fn not_banned(drive: &Drive) -> Result<(), Response> {
    match &drive.ban {
        Some(b) => Err(drive_banned(b)),
        None => Ok(()),
    }
}

/// A ban's reason as the app shows it: trimmed, 1 to [`REASON_MAX_CHARS`] characters, one line.
pub fn reason_ok(reason: &str) -> Result<String, String> {
    let r = reason.trim();
    if r.is_empty() {
        return Err("a reason is required: the app shows it".into());
    }
    if r.chars().count() > REASON_MAX_CHARS {
        return Err(format!(
            "the reason is longer than {REASON_MAX_CHARS} characters"
        ));
    }
    if r.chars().any(char::is_control) {
        return Err("the reason is one line, without control characters".into());
    }
    Ok(r.to_string())
}

/// The ban columns of `drives` and `buckets`, added where `schema apply` has not run yet (as
/// azctl's migrations do).
async fn add_ban_columns<H: HttpPost>(db: &Client<H>) -> Result<(), HranaError> {
    let cols = [
        "drives add column ban_reason text",
        "drives add column ban_until integer",
        "drives add column ban_mac text",
        "buckets add column ban_until integer",
    ];
    for col in cols {
        let sql = format!("alter table {col}");
        match db.execute(&sql, vec![]).await {
            Ok(_) => {}
            Err(e) if e.kind() == Some(StmtKind::DuplicateColumn) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The refusal of a ban or unban transaction whose keys or link blocks changed after its read:
/// it is planned again.
const CUT_CHANGED: &str = "the drive's keys or link blocks changed meanwhile";
/// The refusal of an unban whose drive row changed after its read (another ban or unban).
const BAN_CHANGED: &str = "the drive's ban changed meanwhile";

/// Writes the ban of drive `drive` (bucket `bucket`), MAC'd by `master`, and cuts its links:
/// every credential issued up to the lead past `now` (a signed `revocations` row,
/// [`azlin_proto::creds::revocation_at`]: presigned links die with them), its long-lived keys, its
/// public links; `also` (`azctl drives ban`'s link blocks of the bucket's share manifests) with
/// them. One transaction (ARCH27 K3-2): a failure anywhere leaves no part of a ban - never a drive
/// that says banned while its bucket, keys or links still work - and a long-lived key made
/// meanwhile is revoked too (the transaction is planned again).
#[allow(clippy::too_many_arguments)]
pub async fn ban_drive<'a, H: HttpPost, C: Clock>(
    db: &Client<H>,
    signer: impl Into<rowsig::Signer<'a>>,
    drive: &str,
    bucket: &str,
    reason: &str,
    until: i64,
    by: &str,
    now: UnixSecs<C>,
    also: &[Stmt],
) -> Result<(), HranaError> {
    let signer = signer.into();
    let master = signer.master;
    add_ban_columns(db).await?;
    // the clock the caller names stamps every row of the ban: the Worker's for the dev route, the
    // control database's for `azctl drives ban` (EDGE2-1)
    let secs = now.get();
    let mac = rowsig::row_mac(master, &rowsig::ban_msg(drive, reason, until));
    // the drive's log names the end, never another drive or a customer's data
    let detail = format!("until {}", azlin_proto::time::rfc3339(until));
    // the shares it received: their credentials are minted under their owners' drives
    // (TESTREVIEW27 shares.rs:409)
    let shares = crate::shares::received_share_revocations(db, master, drive, now).await?;
    for _ in 0..rowsig::CAS_TRIES {
        let mut with = Tx::new();
        with.push(Stmt::new(
            "update drives set ban_reason = ?, ban_until = ?, ban_mac = ? where id = ?",
            args![reason, until, mac.clone(), drive],
        ))
        .check(Check::Changed(1), format!("no drive {drive}"))
        .extend([
            drives::revocation(master, drive, None, now),
            Stmt::new(
                "update public_links set revoked_at = ? where bucket = ? and revoked_at is null",
                args![secs, bucket],
            ),
            azlin_proto::private::stmts::lockdown_log(drive, secs, "ban", by, Some(&*detail)),
        ])
        .extend(also.iter().cloned())
        .extend(shares.iter().cloned());
        let keys = "bucket = ?";
        rowsig::revoke_keys_in(
            db,
            master,
            keys,
            args![bucket],
            secs,
            &mut with,
            CUT_CHANGED,
        )
        .await?;
        // the row the nodes act on, signed: no writes and no presigned links from now on
        let ban = |b: &mut Bucket, _: &mut Holds| b.ban_until = Some(until);
        match rowsig::update_bucket_with(db, signer, bucket, &with, ban).await? {
            rowsig::BucketWrite::Written { .. } => return Ok(()),
            rowsig::BucketWrite::Refused(why) if why == CUT_CHANGED => continue,
            rowsig::BucketWrite::Refused(why) => return Err(HranaError::Protocol(why)),
            rowsig::BucketWrite::NoBucket => {
                return Err(HranaError::Protocol(format!("no bucket {bucket}")))
            }
        }
    }
    Err(rowsig::conflict(&format!("the ban of drive {drive}")))
}

/// Lifts the ban of drive `drive`: its fields cleared, the link blocks it made lifted (signed),
/// its bucket back from deleted when the end of the grace marked it so (before the 30 days). One
/// transaction (ARCH27 K3-1): a failure leaves the ban whole, so a run again lifts it, never a
/// drive whose ban is cleared while its bucket stays marked deleted and is purged 30 days later.
/// The ban lifted is the one read: a ban written meanwhile stays (the unban is planned again).
pub async fn unban_drive<'a, H: HttpPost>(
    db: &Client<H>,
    signer: impl Into<rowsig::Signer<'a>>,
    drive: &str,
    bucket: &str,
    by: &str,
    now: i64,
) -> Result<(), HranaError> {
    let signer = signer.into();
    let master = signer.master;
    for _ in 0..rowsig::CAS_TRIES {
        let found = db
            .query(
                "select ban_until, ban_mac from drives where id = ?",
                args![drive],
            )
            .await?;
        let until = found.first().and_then(|r| r.opt_i64("ban_until"));
        let mac = found.first().and_then(|r| r.opt_str("ban_mac"));
        let mut with = Tx::new();
        with.push(Stmt::new(
            "update drives set ban_reason = null, ban_until = null, ban_mac = null where id = ? and ban_until is ? and ban_mac is ?",
            args![drive, until, mac],
        ))
        .check(Check::Changed(1), BAN_CHANGED)
        .push(azlin_proto::private::stmts::lockdown_log(
            drive, now, "unban", by, None,
        ));
        let made = format!("bucket = ? and reason like '{LINK_BLOCK_PREFIX}%'");
        rowsig::lift_link_blocks_in(
            db,
            master,
            &made,
            args![bucket],
            now,
            &mut with,
            CUT_CHANGED,
        )
        .await?;
        // the bucket row the nodes act on: the ban lifted, and the deletion the end of the grace
        // marked taken back (before the leader purges it)
        let lift = |b: &mut Bucket, _: &mut Holds| {
            b.ban_until = None;
            if until.is_some() && b.deleted_at == until {
                b.deleted_at = None;
            }
        };
        match rowsig::update_bucket_with(db, signer, bucket, &with, lift).await? {
            rowsig::BucketWrite::Written { .. } => return Ok(()),
            rowsig::BucketWrite::Refused(why) if why == CUT_CHANGED || why == BAN_CHANGED => {
                continue
            }
            rowsig::BucketWrite::Refused(why) => return Err(HranaError::Protocol(why)),
            rowsig::BucketWrite::NoBucket => {
                return Err(HranaError::Protocol(format!("no bucket {bucket}")))
            }
        }
    }
    Err(rowsig::conflict(&format!("the unban of drive {drive}")))
}

/// The tick: every ban whose grace is over and whose bucket is not marked deleted yet - the
/// bucket marked deleted at the grace's end (signed), every credential cut, the drive's log, in
/// one transaction that holds only while the ban the query read is still there (ARCH27 K2-19):
/// a ban lifted after the query is not acted on, so its bucket is never purged. No unsigned column of the drive hides a ban
/// from this query: `deleted_at` is a writer's to plant (X-DELTA-MONEY11-3, as X-DELTA-SCHEMA-MONEY2-2 for the unpaid hold
/// and the lock), a retired pool drive has no ban, and the ban's own MAC is what says it is the token server's.
pub async fn lock_bans<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    let sql = "select d.id, d.bucket, d.ban_reason, d.ban_until, d.ban_mac from drives d join buckets b on b.name = d.bucket where d.ban_until is not null and d.ban_until <= ? and b.deleted_at is null order by d.id";
    // a database without the ban columns is behind the code: the sweep fails (and the tick says
    // so) rather than finding nobody to lock (REVIEW28 X-AR3-N6)
    let due = svc
        .dbs
        .accounts
        .query(sql, args![now])
        .await
        .map_err(db_err)?;
    // only a ban a generation that is not retired MAC'd marks a bucket deleted (RCONTROL17 RC3);
    // the answers' refusals (`load_drive`) take any held one: they only take access away
    let held = svc.verifying_masters(now).await?;
    // one drive that cannot be locked does not hold the others back (MONEY-APPS-14)
    let mut sweep = drives::Sweep::default();
    for r in due.iter() {
        let done = lock_ban(svc, &r, &held, now).await;
        sweep.note("a ban's lock failed", done);
    }
    sweep.end()
}

/// One drive of [`lock_bans`]'s query.
async fn lock_ban<H: HttpPost>(
    svc: &Service<H>,
    r: &azlin_proto::hrana::Row<'_>,
    held: &[MasterKey],
    now: i64,
) -> Result<(), Response> {
    let id = r.str("id");
    let Some(ban) = ban_of(r, &id, held) else {
        return Ok(());
    };
    let bucket = r.str("bucket");
    let master = svc.current_master().await?;
    let detail = format!(
        "grace over; purged 30 days after {}",
        azlin_proto::time::rfc3339(ban.until)
    );
    let mut with = Tx::new();
    with.check(
        Check::Exists(
            "select 1 from drives where id = ? and ban_until = ? and ban_mac is ?".into(),
            args![id.clone(), ban.until, r.opt_str("ban_mac")],
        ),
        "the ban was lifted meanwhile",
    )
    .extend([
        drives::revocation(&master, &id, None, UnixSecs::<WorkerClock>::new(now)),
        azlin_proto::private::stmts::lockdown_log(&id, now, "ban_locked", "ban", Some(&*detail)),
    ]);
    // the shares it received: their credentials end with its own
    with.extend(
        crate::shares::received_share_revocations(
            &svc.dbs.ctl,
            &master,
            &id,
            UnixSecs::<WorkerClock>::new(now),
        )
        .await
        .map_err(db_err)?,
    );
    // the cancelled drives' rule (D48): the leader purges it 30 days after this
    let mark = |b: &mut Bucket, _: &mut Holds| b.deleted_at = Some(ban.until);
    // a ban lifted meanwhile: nothing written, nothing to do
    drives::change_bucket_with(svc, &bucket, UnixSecs::new(now), &with, mark).await?;
    Ok(())
}

/// `POST /v1/drives/{id}/ban {"reason", "grace_secs"}` (dev servers only, like `read_only`): the
/// ban `azctl drives ban` writes, for the conformance suite.
pub async fn dev_ban<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    if !svc.config().dev {
        return Err(Response::error(404, "not_found", "no such route"));
    }
    let drive = drives::load_drive(svc, id).await?;
    let body = req.json();
    let given = body.get("reason").and_then(|r| r.as_str()).unwrap_or("");
    let reason = reason_ok(given).map_err(|e| Response::error(400, "bad_request", e))?;
    let grace = body
        .get("grace_secs")
        .and_then(|g| g.as_i64())
        .unwrap_or(0)
        .clamp(0, MAX_GRACE_HOURS * 3600);
    let until = now + grace;
    let keys = svc.signer(UnixSecs::new(now)).await?;
    ban_drive(
        &svc.dbs.accounts,
        keys.signer(),
        id,
        &drive.bucket,
        &reason,
        until,
        "dev",
        UnixSecs::<WorkerClock>::new(now),
        &[],
    )
    .await
    .map_err(db_err)?;
    let until = azlin_proto::time::rfc3339(until);
    Ok(Response::json(200, json!({ "ban_until": until })))
}

/// `POST /v1/drives/{id}/unban` (dev servers only).
pub async fn dev_unban<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let _ = req;
    if !svc.config().dev {
        return Err(Response::error(404, "not_found", "no such route"));
    }
    let drive = drives::load_drive(svc, id).await?;
    let keys = svc.signer(UnixSecs::new(now)).await?;
    unban_drive(
        &svc.dbs.accounts,
        keys.signer(),
        id,
        &drive.bucket,
        "dev",
        now,
    )
    .await
    .map_err(db_err)?;
    Ok(Response::json(200, json!({ "unbanned": true })))
}

#[cfg(test)]
#[path = "tests/ban_tests.rs"]
mod tests;
