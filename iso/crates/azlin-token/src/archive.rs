//! The cold archive, on the token server's side.
//!
//! An unpaid drive whose read-only time is over is locked by the tick, once ([`lock_lapsed`]):
//! its bucket row says so (signed), so the nodes serve it to nobody but the operator, who
//! moves its files to an offline disk (`azctl archive`). Its devices keep their tokens, but a
//! refresh is refused with where the drive stands ([`refused_refresh`]) and nothing new is
//! granted on it ([`not_locked`]).
//!
//! The drive comes back only to its owner. Azlin keeps no name or address of anyone, so the
//! only proof is a key the owner holds: one of the drive's recovery keys, or the key one of its
//! devices registered while the drive was open ([`register_device_key`]). The owner signs a
//! challenge of this server ([`challenge`], [`proof`]); a challenge is answered once. A payment
//! on a locked drive waits for that proof ([`may_pay`]) and counts from the drive's old period
//! end ([`add_period`]), so the three months it was kept for its owner are paid first. When both are done
//! ([`restore_due`]) the drive opens at once if its files never left the servers ([`reopen`]),
//! else it waits for the operator who brings them back from the disk.
//!
//! Nothing here deletes anything.

use azlin_contract::{
    archive_proof_message, device_key_message, paid_through, pay_through, period_after_restore,
    ArchiveChallenge, ArchiveProof, ArchiveRefusal, ArchiveState, ArchiveWire, DeviceKeyAnswer,
    DeviceKeyRegistration, ProofKey, RedeemRefusal, RefreshRefusal, Rfc3339,
    ARCHIVE_CHALLENGE_SECS, ARCHIVE_KEEP_SECS, LOCK_AFTER_SECS,
};
use azlin_proto::hrana::{Client, HranaError, HttpPost, Row, Stmt};
use azlin_proto::master::MasterKey;
use azlin_proto::{args, keys, rowsig};
use serde_json::json;

use crate::drives::{self, Drive};
use crate::{db_err, recovery, ApiResult, Request, Response, Service};

/// A drive's status while it is locked and nobody brings it back yet.
pub const ARCHIVED: &str = "archived";
/// A drive's status once its owner proved it and paid, while an operator brings its files
/// back from the offline disk.
pub const RESTORE_PENDING: &str = "restore_pending";

/// Whether a drive's status says it is locked.
pub fn is_locked(status: &str) -> bool {
    status == ARCHIVED || status == RESTORE_PENDING
}

/// A drive's newest row in the cold archive's index (`drive_archives`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    pub drive: String,
    pub bucket: String,
    /// When it was locked: its period end then, plus its grace and its read-only time.
    pub locked_at: i64,
    /// `locked`, `restore_pending` or `restored`.
    pub state: String,
    /// The offline disk its files went to, and the folder on it, once exported.
    pub disk_label: Option<String>,
    pub disk_path: Option<String>,
    /// When the live copy was dropped after a verified export: from then on the files are only
    /// on the disk, and bringing the drive back needs the operator.
    pub released_at: Option<i64>,
    /// When its owner proved it is theirs, and with which key (`recovery_key:<id>`,
    /// `device_key:<id>`).
    pub proof_at: Option<i64>,
    pub proof_key: Option<String>,
}

fn row_archive(r: Row<'_>) -> Archive {
    Archive {
        drive: r.str("drive"),
        bucket: r.str("bucket"),
        locked_at: r.i64("locked_at"),
        state: r.str("state"),
        disk_label: r.opt_str("disk_label"),
        disk_path: r.opt_str("disk_path"),
        released_at: r.opt_i64("released_at"),
        proof_at: r.opt_i64("proof_at"),
        proof_key: r.opt_str("proof_key"),
    }
}

/// Whether a database error only says the table is not there yet (a schema of before).
fn no_table(e: &HranaError) -> bool {
    matches!(e, HranaError::Stmt(msg, _) if msg.contains("no such table"))
}

/// The newest archive of `drive`; none before the table exists.
pub async fn current<H: HttpPost>(
    db: &Client<H>,
    drive: &str,
) -> Result<Option<Archive>, HranaError> {
    let sql = "select * from drive_archives where drive = ? order by locked_at desc limit 1";
    match db.query(sql, args![drive]).await {
        Ok(rows) => Ok(rows.first().map(row_archive)),
        Err(e) if no_table(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Where a locked drive stands, as the apps are told: its state from the drive's status, the
/// day it was locked from its archive row (or, before the row is there, from its period).
pub fn wire(drive: &Drive, archive: Option<&Archive>) -> ArchiveWire {
    let locked_at = archive.map_or_else(
        || drive.period_until.unwrap_or(0) + LOCK_AFTER_SECS,
        |a| a.locked_at,
    );
    let state = if drive.status == RESTORE_PENDING {
        ArchiveState::RestorePending
    } else {
        ArchiveState::Locked
    };
    ArchiveWire {
        state,
        locked_at: Rfc3339::from_unix(locked_at),
        pay_through: Rfc3339::from_unix(pay_through(locked_at)),
        proven: archive.is_some_and(|a| a.proof_at.is_some()),
    }
}

/// A refresh of a locked drive, refused before its token is spent: where the drive stands.
pub fn refused_refresh(wire: ArchiveWire) -> Response {
    let mut body = serde_json::to_value(RefreshRefusal::DriveArchived(wire))
        .unwrap_or_else(|_| json!({"error": "drive_archived"}));
    body["message"] = json!(
        "this drive is locked: unpaid past its read-only time, its files are in offline storage"
    );
    Response::json(403, body)
}

/// Refuses what a locked drive cannot do (new members, keys, restores, shares, device keys):
/// nothing is read or written until it is back.
pub(crate) fn not_locked(drive: &Drive) -> Result<(), Response> {
    if is_locked(&drive.status) {
        let why = "this drive is locked until its owner gets it back";
        return Err(Response::error(403, "drive_archived", why));
    }
    Ok(())
}

/// A refused proof as the contract words it, at its status, with a sentence for logs.
fn refused(refusal: ArchiveRefusal, why: &str) -> Response {
    let mut body =
        serde_json::to_value(&refusal).unwrap_or_else(|_| json!({"error": refusal.as_str()}));
    body["message"] = json!(why);
    Response::json(refusal.status(), body)
}

// ---- the lock --------------------------------------------------------------------------------

/// The unpaid drives whose read-only time is over (the documented expiry: writable 14 days after
/// the period, then read-only for 90): locked, once. The drive row first, guarded by its period
/// so a drive paid meanwhile stays open, in one transaction with its row in the archive's index
/// (kept at least ten years) and a line in its log; then its bucket row, signed, which makes the
/// nodes serve it to nobody but the operator. A drive whose bucket did not take the lock (a
/// failure in between) is found again and its bucket locked. Nothing is deleted. Run by the
/// tick, a hundred at a time.
pub async fn lock_lapsed<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    let cutoff = now - LOCK_AFTER_SECS;
    let sql = "select d.id, d.bucket, d.status, d.period_until from drives d join buckets b on b.name = d.bucket where d.deleted_at is null and b.deleted_at is null and d.period_until is not null and ((d.status in ('active', 'read_only') and d.period_until < ?) or (d.status in ('archived', 'restore_pending') and coalesce(b.read_only_reason, '') != 'archived')) limit 100";
    let due = svc.db.query(sql, args![cutoff]).await.map_err(db_err)?;
    for r in due.iter() {
        let (id, bucket) = (r.str("id"), r.str("bucket"));
        if !is_locked(&r.str("status")) {
            let period_until = r.i64("period_until");
            let locked = lock_rows(&svc.db, &id, &bucket, period_until, now)
                .await
                .map_err(db_err)?;
            if !locked {
                continue;
            }
        }
        drives::change_bucket(svc, &bucket, |b| b.lock_archived()).await?;
    }
    Ok(())
}

/// The drive row's lock, its archive row and its log line in one transaction: all of them, or
/// none when the drive was paid meanwhile (its period moved). Whether it locked.
async fn lock_rows<H: HttpPost>(
    db: &Client<H>,
    drive: &str,
    bucket: &str,
    period_until: i64,
    now: i64,
) -> Result<bool, HranaError> {
    let locked_at = period_until + LOCK_AFTER_SECS;
    let detail = format!(
        "unpaid since {}: locked on {}, its files go to offline storage and are kept until {} at the least; nothing is deleted, its owner who proves it and pays gets it back",
        azlin_proto::time::rfc3339(period_until),
        azlin_proto::time::rfc3339(locked_at),
        azlin_proto::time::rfc3339(locked_at + ARCHIVE_KEEP_SECS),
    );
    let stmts = [
        Stmt::new(
            "update drives set status = 'archived' where id = ? and status in ('active', 'read_only') and period_until = ?",
            args![drive, period_until],
        ),
        Stmt::new(
            "insert or ignore into drive_archives(drive, bucket, locked_at, period_until, state, keep_until) select ?, ?, ?, ?, 'locked', ? where changes() = 1",
            args![drive, bucket, locked_at, period_until, locked_at + ARCHIVE_KEEP_SECS],
        ),
        logged_if_changed(drive, now, "archived", &detail),
    ];
    let rows = db.transaction(&stmts).await?;
    Ok(rows.first().map_or(0, |r| r.affected_rows) == 1)
}

/// A line in the drive's log by the policy, written only when the statement before it in the
/// same transaction changed a row: a step taken twice at once is logged once.
fn logged_if_changed(drive: &str, now: i64, action: &str, detail: &str) -> Stmt {
    Stmt::new(
        "insert into lockdown_log(drive, at, action, authorized_by, detail) select ?, ?, ?, ?, ? where changes() = 1",
        args![drive, now, action, "policy", detail],
    )
}

// ---- paying for a locked drive ---------------------------------------------------------------

/// The statement that adds `secs` to a drive's period. A locked drive's days count from its old
/// period end, so the time it was kept unpaid is paid first, and it stays locked; any other
/// drive's count from `tomorrow` when its period ran out, and it is open again. One statement,
/// so a lock and a payment at the same moment never meet halfway.
pub fn add_period(drive: &str, tomorrow: i64, secs: i64) -> Stmt {
    Stmt::new(
        "update drives set period_until = case when status in ('archived', 'restore_pending') then coalesce(period_until, 0) else max(coalesce(period_until, 0), ?) end + ?, status = case when status in ('archived', 'restore_pending') then status else 'active' end where id = ?",
        args![tomorrow, secs, drive],
    )
}

/// Whether a payment may go to `drive` now: a locked drive comes back only to its owner, so the
/// owner's proof comes first. Refused with `archive_proof_required` (403) before anything is
/// spent.
pub async fn may_pay<H: HttpPost>(svc: &Service<H>, drive: &Drive) -> Result<(), Response> {
    if !is_locked(&drive.status) {
        return Ok(());
    }
    let archive = current(&svc.db, &drive.id).await.map_err(db_err)?;
    if archive.is_some_and(|a| a.proof_at.is_some()) {
        return Ok(());
    }
    let refusal = RedeemRefusal::ArchiveProofRequired;
    let mut body = serde_json::to_value(&refusal)
        .unwrap_or_else(|_| json!({"error": "archive_proof_required"}));
    body["message"] = json!(
        "this drive is locked: prove it is yours with its recovery code or one of its devices first; nothing was spent"
    );
    Err(Response::json(refusal.status(), body))
}

/// After a payment or a proof: brings a locked drive back when its owner proved it and its
/// period reaches its `pay_through` (three months after its old period end). At once when its files never left the servers (no
/// verified export dropped the live copy), else as the operator's task: the drive is
/// `restore_pending`, its archive row too, and its log names the disk the files are on, once.
/// What the drive is then: its archive while it stays locked, none once it is open.
pub async fn restore_due<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: i64,
) -> Result<Option<ArchiveWire>, Response> {
    let drive = drives::load_drive(svc, id).await?;
    if !is_locked(&drive.status) {
        return Ok(None);
    }
    let archive = current(&svc.db, id).await.map_err(db_err)?;
    let Some(a) = archive else {
        return Ok(Some(wire(&drive, None)));
    };
    let period_until = drive.period_until.unwrap_or(0);
    let due = drive.status == ARCHIVED
        && a.proof_at.is_some()
        && paid_through(period_until, pay_through(a.locked_at));
    if !due {
        return Ok(Some(wire(&drive, Some(&a))));
    }
    if a.released_at.is_none() {
        let master = svc.current_master().await?;
        let opened = reopen(
            &svc.db,
            &master,
            &Reopen {
                drive: &drive.id,
                bucket: &drive.bucket,
                period_until,
                pay_through: pay_through(a.locked_at),
                locked_at: a.locked_at,
            },
            "policy",
            now,
        )
        .await
        .map_err(db_err)?;
        if opened {
            return Ok(None);
        }
        return Ok(Some(wire(&drive, Some(&a))));
    }
    let detail = format!(
        "proven and its three months paid: bring its files back from disk {} ({}) with `azctl archive import {id} --from <the folder>`",
        a.disk_label.as_deref().unwrap_or("?"),
        a.disk_path.as_deref().unwrap_or("?"),
    );
    let day = azlin_proto::time::day_start(now);
    // the drive row decides: the log line only with it, the archive row's request day only once
    let stmts = [
        Stmt::new(
            "update drives set status = 'restore_pending' where id = ? and status = 'archived'",
            args![id],
        ),
        logged_if_changed(id, now, "restore_pending", &detail),
        Stmt::new(
            "update drive_archives set state = 'restore_pending', restore_requested_at = ? where drive = ? and locked_at = ? and state = 'locked'",
            args![day, id, a.locked_at],
        ),
    ];
    svc.db.transaction(&stmts).await.map_err(db_err)?;
    let mut answer = wire(&drive, Some(&a));
    answer.state = ArchiveState::RestorePending;
    Ok(Some(answer))
}

/// The locked drive [`reopen`] opens: its id and bucket, its period as it stands (counted from
/// its old period end), the day that period had to reach ([`pay_through`]) and the day it was
/// locked (its archive row's key).
#[derive(Debug, Clone, Copy)]
pub struct Reopen<'a> {
    pub drive: &'a str,
    pub bucket: &'a str,
    pub period_until: i64,
    pub pay_through: i64,
    pub locked_at: i64,
}

/// Opens a locked drive again, its files on the servers (they never left, or the operator
/// brought them back and checked them, `azctl archive import`): the days paid beyond its
/// `pay_through` start tomorrow ([`period_after_restore`]), the drive is active, its archive row
/// restored with who did it (`by`), its log says so, and its bucket is unlocked last (signed) -
/// a failure before that leaves the drive locked, and the step runs again. Whether it opened
/// (not when its period moved meanwhile: asked again, it does).
pub async fn reopen<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    it: &Reopen<'_>,
    by: &str,
    now: i64,
) -> Result<bool, HranaError> {
    let tomorrow = azlin_proto::time::day_start(now) + 86_400;
    let until = period_after_restore(it.period_until, it.pay_through, tomorrow);
    let changed = db
        .execute(
            "update drives set status = 'active', period_until = ? where id = ? and status in ('archived', 'restore_pending') and period_until = ?",
            args![until, it.drive, it.period_until],
        )
        .await?;
    if changed != 1 {
        return Ok(false);
    }
    let day = azlin_proto::time::day_start(now);
    let detail = format!(
        "back: its files on the servers, paid until {}",
        azlin_proto::time::rfc3339(until)
    );
    db.execute_many(&[
        Stmt::new(
            "update drive_archives set state = 'restored', restored_at = ?, restored_by = ? where drive = ? and locked_at = ?",
            args![day, by, it.drive, it.locked_at],
        ),
        azlin_proto::stmts::lockdown_log(it.drive, now, "archive_restored", by, Some(&detail)),
    ])
    .await?;
    rowsig::update_bucket(db, master, it.bucket, |b| b.unlock_archived()).await?;
    Ok(true)
}

// ---- the owner's proof -----------------------------------------------------------------------

/// What a challenge's MAC covers: its drive, its expiry and its random part.
fn challenge_msg(drive: &str, expires: i64, nonce: &str) -> Vec<u8> {
    rowsig::Msg::new("archive_challenge")
        .text(drive)
        .int(expires)
        .text(nonce)
        .bytes()
}

/// The random part of `c` when it is a challenge of this server for `drive`, still good at
/// `now`.
fn challenge_nonce(held: &[MasterKey], drive: &str, c: &str, now: i64) -> Option<String> {
    let mut parts = c.splitn(5, '.');
    let (Some("ac1"), Some(named), Some(expires), Some(nonce), Some(mac)) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    if named != drive {
        return None;
    }
    let expires = expires.parse::<i64>().ok()?;
    if expires <= now || expires > now + ARCHIVE_CHALLENGE_SECS {
        return None;
    }
    rowsig::mac_ok(held, &challenge_msg(drive, expires, nonce), Some(mac))
        .then(|| nonce.to_string())
}

/// `POST /v1/drives/{id}/archive/challenge` (the drive token): what the owner's key signs to
/// prove a locked drive is theirs, `ac1.<drive>.<expires>.<random>.<mac>`, good for
/// [`ARCHIVE_CHALLENGE_SECS`]. Nothing is stored: a token master's MAC makes it this server's
/// and this drive's, and [`proof`] counts it once.
pub async fn challenge<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate_read(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    if !is_locked(&drive.status) {
        return Err(refused(ArchiveRefusal::NotArchived, "the drive is not locked"));
    }
    let held = svc.config().masters();
    let master = crate::pick_master(&held, &[])
        .ok_or_else(|| Response::error(500, "internal", "no token master"))?;
    let expires = now + ARCHIVE_CHALLENGE_SECS;
    let nonce = azlin_proto::b64url(&azlin_proto::random_vec(18));
    let mac = rowsig::row_mac(&master, &challenge_msg(id, expires, &nonce));
    let answer = ArchiveChallenge {
        challenge: format!("ac1.{id}.{expires}.{nonce}.{mac}"),
        expires_at: Rfc3339::from_unix(expires),
    };
    Ok(Response::answer(200, &answer))
}

/// A key that may prove the owner, as the proof needs it.
struct ProvingKey {
    /// `recovery_key:<id>` or `device_key:<id>`: what the archive row and the log name.
    name: String,
    pubkey: String,
    /// A token master MAC'd it (a key a database writer planted proves nothing).
    verified: bool,
}

/// The drive's recovery keys as proving keys.
async fn recovery_keys<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    now: i64,
) -> Result<Vec<(String, ProvingKey)>, Response> {
    let held = svc.verifying_masters(now).await?;
    Ok(recovery::keys_of(svc, drive)
        .await?
        .into_iter()
        .map(|k| {
            let key = ProvingKey {
                name: format!("recovery_key:{}", k.id),
                pubkey: k.pubkey.clone(),
                verified: k.verified(&held),
            };
            (k.id, key)
        })
        .collect())
}

/// What a device key's MAC covers.
pub fn device_key_msg(id: &str, drive: &str, family: &str, pubkey: &str) -> Vec<u8> {
    rowsig::Msg::new("device_keys")
        .text(id)
        .text(drive)
        .text(family)
        .text(pubkey)
        .bytes()
}

/// The keys of the drive's devices that are still its devices (their token family not
/// revoked), as proving keys; none before the table exists.
async fn device_keys<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    now: i64,
) -> Result<Vec<(String, ProvingKey)>, Response> {
    let sql = "select k.id, k.drive, k.family, k.pubkey, k.mac from device_keys k join drive_tokens t on t.family = k.family and t.drive = k.drive where k.drive = ? and t.revoked_at is null order by k.id";
    let rows = match svc.db.query(sql, args![drive]).await {
        Ok(rows) => rows,
        Err(e) if no_table(&e) => return Ok(Vec::new()),
        Err(e) => return Err(db_err(e)),
    };
    let held = svc.verifying_masters(now).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let (id, family, pubkey) = (r.str("id"), r.str("family"), r.str("pubkey"));
            let msg = device_key_msg(&id, drive, &family, &pubkey);
            let key = ProvingKey {
                name: format!("device_key:{id}"),
                verified: rowsig::mac_ok(&held, &msg, r.opt_str("mac").as_deref()),
                pubkey,
            };
            (id, key)
        })
        .collect())
}

/// `POST /v1/drives/{id}/archive/proof` (the drive token, an [`ArchiveProof`]): the owner's
/// signature over [`archive_proof_message`] of a [`challenge`], by one of the drive's recovery
/// keys or one of its devices' keys. Refused: a drive that is not locked (409), a challenge
/// that is not this server's for this drive or ran out (401), no key of the drive that made the
/// signature (401), a drive without any key (403: it cannot be brought back), a key no token
/// master MAC'd (503), a challenge answered before (409). The challenge is counted only after
/// the signature checked out, so a wrong key spends nothing. Proven, the drive's archive row
/// and log say so, and the drive comes back when it is paid ([`restore_due`]).
pub async fn proof<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate_read(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    if !is_locked(&drive.status) {
        return Err(refused(ArchiveRefusal::NotArchived, "the drive is not locked"));
    }
    let Ok(given) = serde_json::from_value::<ArchiveProof>(req.json()) else {
        let why = "{\"challenge\", \"key\": \"recovery_key\" | \"device_key\", \"key_id\"?, \"signature\"}";
        return Err(refused(ArchiveRefusal::BadRequest, why));
    };
    let held = svc.config().masters();
    let Some(nonce) = challenge_nonce(&held, id, &given.challenge, now) else {
        let why = "a challenge of POST /v1/drives/{id}/archive/challenge, at most 5 minutes old";
        return Err(refused(ArchiveRefusal::BadChallenge, why));
    };
    let recovery = recovery_keys(svc, &drive, now).await?;
    let devices = device_keys(svc, id, now).await?;
    if recovery.is_empty() && devices.is_empty() {
        let why = "the drive has no recovery key and no device key: nothing can prove whose it is";
        return Err(refused(ArchiveRefusal::NoKey, why));
    }
    let candidates = match given.key {
        ProofKey::RecoveryKey => recovery,
        ProofKey::DeviceKey => devices,
        ProofKey::Unknown => {
            let why = "key: recovery_key or device_key";
            return Err(refused(ArchiveRefusal::BadRequest, why));
        }
    };
    let msg = archive_proof_message(id, &given.challenge);
    let signer = candidates
        .into_iter()
        .filter(|(key_id, _)| {
            given
                .key_id
                .as_deref()
                .is_none_or(|w| w == key_id.as_str())
        })
        .map(|(_, key)| key)
        .find(|k| keys::ed::verify_b64(&k.pubkey, msg.as_bytes(), &given.signature).is_ok())
        .ok_or_else(|| refused(ArchiveRefusal::BadSignature, "no key of the drive signed it"))?;
    if !signer.verified {
        let why = "the key is not verified yet; ask again later";
        return Err(refused(ArchiveRefusal::NotVerified, why));
    }
    // the challenge counts once: a captured proof, sent again, proves nothing again
    drives::recovery_nonce_once(svc, id, &format!("archive:{nonce}"))
        .await
        .map_err(|r| {
            if r.status == 409 {
                refused(ArchiveRefusal::ChallengeUsed, "this challenge was answered before")
            } else {
                r
            }
        })?;
    let Some(a) = current(&svc.db, id).await.map_err(db_err)? else {
        let why = "the drive's archive is not recorded yet; try again";
        return Err(Response::error(503, "try_again", why));
    };
    let day = azlin_proto::time::day_start(now);
    let detail = format!("proved by {}", signer.name);
    svc.db
        .execute_many(&[
            Stmt::new(
                "update drive_archives set proof_at = ?, proof_key = ? where drive = ? and locked_at = ?",
                args![day, signer.name.clone(), id, a.locked_at],
            ),
            azlin_proto::stmts::lockdown_log(id, now, "archive_proof", &member, Some(&detail)),
        ])
        .await
        .map_err(db_err)?;
    match restore_due(svc, id, now).await? {
        Some(mut wire) => {
            wire.proven = true;
            Ok(Response::answer(200, &wire))
        }
        // its files never left the servers: open again at once
        None => Ok(Response::json(200, json!({"state": "restored"}))),
    }
}

// ---- device keys -----------------------------------------------------------------------------

/// `POST /v1/drives/{id}/device_keys` (the drive token, a [`DeviceKeyRegistration`]): this
/// device's Ed25519 key for the drive, with its signature over [`device_key_message`] (the
/// device holds the private half). It proves the owner if the drive is ever locked
/// ([`proof`]), as long as the device's token family is not revoked. Taken only while the drive
/// is open, so a key cannot be added once the drive is locked; at most
/// [`drives::DEVICES_MAX`] per drive. The same key again answers its id; 201 a new one.
pub async fn register_device_key<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let (family, member) = drives::authenticate(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    crate::ban::not_banned(&drive)?;
    not_locked(&drive)?;
    let bad = |why: &str| Response::error(400, "bad_request", why.to_string());
    let given = serde_json::from_value::<DeviceKeyRegistration>(req.json())
        .map_err(|_| bad("{\"public_key\", \"signature\"}"))?;
    let vk = keys::ed::verifying_key_from_b64(&given.public_key)
        .map_err(|_| bad("public_key: an Ed25519 key, 32 bytes in base64"))?;
    let signed = device_key_message(id, &given.public_key);
    keys::ed::verify_b64(&given.public_key, signed.as_bytes(), &given.signature).map_err(|_| {
        Response::error(401, "bad_signature", "the key did not sign its registration")
    })?;
    let pubkey = azlin_proto::b64(vk.as_bytes());
    let found = svc
        .db
        .query(
            "select id from device_keys where drive = ? and pubkey = ?",
            args![id, pubkey.clone()],
        )
        .await
        .map_err(db_err)?;
    if let Some(r) = found.first() {
        return Ok(Response::answer(200, &DeviceKeyAnswer { key_id: r.str("id") }));
    }
    let count = svc
        .db
        .query("select count(*) as n from device_keys where drive = ?", args![id])
        .await
        .map_err(db_err)?;
    if count.first().map_or(0, |r| r.i64("n")) >= drives::DEVICES_MAX {
        let why = "this drive holds as many device keys as it may";
        return Err(Response::error(409, "too_many_keys", why));
    }
    let key_id = format!(
        "dk_{}",
        azlin_proto::b32(&azlin_proto::random_vec(10)).to_ascii_lowercase()
    );
    let master = svc.current_master().await?;
    let mac = rowsig::row_mac(&master, &device_key_msg(&key_id, id, &family, &pubkey));
    let day = azlin_proto::time::day_start(now);
    svc.db
        .execute(
            "insert into device_keys(id, drive, family, pubkey, created_at, mac) values(?, ?, ?, ?, ?, ?)",
            args![key_id.clone(), id, family, pubkey, day, mac],
        )
        .await
        .map_err(db_err)?;
    Ok(Response::answer(201, &DeviceKeyAnswer { key_id }))
}

#[cfg(test)]
#[path = "tests/expiry_tests.rs"]
mod expiry_tests;

#[cfg(test)]
#[path = "tests/archive_tests.rs"]
mod tests;
