//! The cold archive, on the token server's side.
//!
//! An unpaid drive whose read-only time is over is locked by the tick, once ([`lock_lapsed`]):
//! its bucket row says so (signed), so the nodes serve it to nobody but the operator, who
//! moves its files to an offline disk (`azctl archive`). Its devices keep their tokens, but a
//! refresh is refused with where the drive stands ([`refused_refresh`]) and nothing new is
//! granted on it ([`not_locked`]).
//!
//! The drive comes back only to its owner. Azlin keeps no name or address of anyone, so the
//! only proof is a key the owner holds: one of the drive's recovery keys (the recovery code's, a
//! passkey), checked the one way every recovery key's signature is (recovery.rs), or a device
//! key - registered by a device of the drive while it held the drive ([`register_device_key`]),
//! kept apart from the recovery keys and good for a restore only: a recovery lockdown never
//! takes one. The owner signs the statement of a challenge
//! of this server ([`challenge`], [`proof`]): its purpose, the drive, the nonce, the expiry and
//! the paid checkout it unlocks, counted once. The checkout's months not issued yet pay the
//! three months the drive owes at once; period tokens on a locked drive wait for the proof
//! ([`may_pay`]) and count from its old period end ([`add_period`]). When both are done
//! ([`restore_due`]) the drive opens at once if its files never left the servers ([`reopen`]),
//! else it waits for the operator who brings them back from the disk.
//!
//! Nothing here deletes anything.

use azlin_contract::{
    archive_statement, device_key_statement, months_owed, paid_through, pay_through,
    period_after_restore, ArchiveChallenge, ArchiveProof, ArchiveRefusal, ArchiveState,
    ArchiveWire, DeviceKeyAnswer, DeviceKeyRegistration, RedeemRefusal, RefreshRefusal, Rfc3339,
    ARCHIVE_CHALLENGE_SECS, INSTALMENT_SECS, LOCK_AFTER_SECS,
};
use azlin_proto::hrana::{Check, Client, HranaError, HttpPost, Row, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_proto::{args, keys, rowsig};
use serde_json::json;

use crate::drives::{self, Drive};
use crate::{db_err, money_seal, recovery, ApiResult, Request, Response, Service};

/// Why a device key is refused: the drive holds [`drives::DEVICES_MAX`] with it (REVIEW28 T1-4).
const DEVICE_KEYS_FULL: &str = "the drive holds as many device keys as it may";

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

/// A drive's archive row, as the columns say it: one that does not read is an error, not a drive
/// locked at 1970 with no state (REVIEW28 X-AR3-N7).
fn row_archive(r: Row<'_>) -> Result<Archive, azlin_proto::hrana::ColumnError> {
    Ok(Archive {
        drive: r.text("drive")?,
        bucket: r.text("bucket")?,
        locked_at: r.int("locked_at")?,
        state: r.text("state")?,
        disk_label: r.opt_text("disk_label")?,
        disk_path: r.opt_text("disk_path")?,
        released_at: r.opt_int("released_at")?,
        proof_at: r.opt_int("proof_at")?,
        proof_key: r.opt_text("proof_key")?,
    })
}

/// The newest archive of `drive`; none when it has none. A database without the table is behind
/// the code (an error), not a drive without an archive: a locked drive's owner would be told no
/// proof was ever made (REVIEW28 X-AR3-N6).
pub async fn current<H: HttpPost>(
    db: &Client<H>,
    drive: &str,
) -> Result<Option<Archive>, HranaError> {
    let sql = "select * from drive_archives where drive = ? order by locked_at desc limit 1";
    let rows = db.query(sql, args![drive]).await?;
    rows.first()
        .map(row_archive)
        .transpose()
        .map_err(|e| HranaError::Protocol(format!("a drive's archive row does not read: {e}")))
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
/// the period, then read-only for 90): locked, once. The drive row first, guarded by its version
/// so a drive paid meanwhile stays open, in one transaction with its row in the archive's index
/// (no date: the archive is one offline copy, and no time of keeping is promised; nothing
/// deletes it on its own, the owner 2026-10-29) and a line in its log; then its bucket row,
/// signed, which makes the
/// nodes serve it to nobody but the operator. A drive whose bucket did not take the lock (a
/// failure in between) is found again and its bucket locked. Nothing is deleted. Run by the
/// tick, a hundred at a time. Each drive is judged as its MAC vouches for it (WO-1): the
/// select only names the candidates.
pub async fn lock_lapsed<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    let cutoff = now - LOCK_AFTER_SECS;
    let sql = "select d.id from drives d join buckets b on b.name = d.bucket where b.deleted_at is null and d.period_until is not null and ((d.status in ('active', 'read_only') and d.period_until < ?) or (d.status in ('archived', 'restore_pending') and coalesce(b.read_only_reason, '') != 'archived')) order by d.id limit 100";
    let due = svc
        .dbs
        .accounts
        .query(sql, args![cutoff])
        .await
        .map_err(db_err)?;
    // one drive that cannot be locked does not hold the others back (MONEY-APPS-14)
    let mut sweep = drives::Sweep::default();
    for r in due.iter() {
        let done = match r.text("id") {
            Ok(id) => lock_one(svc, &id, now).await,
            Err(e) => Err(crate::row_err(e)),
        };
        sweep.note("an unpaid drive's lock failed", done);
    }
    sweep.end()
}

/// One drive of [`lock_lapsed`]'s query, as its MAC vouches for it: a record that does not verify
/// is locked by nobody (its bucket takes the unpaid hold, [`drives::entitlement::hold_unverified`]).
async fn lock_one<H: HttpPost>(svc: &Service<H>, id: &str, now: i64) -> Result<(), Response> {
    let read = match drives::entitlement::check(svc, id, drives::entitlement::day(now)).await? {
        drives::entitlement::Checked::Gone => return Ok(()),
        drives::entitlement::Checked::Verified(read) => read,
        drives::entitlement::Checked::Unverified(trust) => {
            return Err(
                drives::entitlement::hold_unverified(svc, id, trust, UnixSecs::new(now)).await,
            )
        }
    };
    let f = &read.row.fields;
    if !is_locked(&f.status) {
        // the read-only time over, on the period the MAC vouches for
        let lapsed = matches!(f.status.as_str(), "active" | "read_only")
            && f.period_until
                .is_some_and(|p| p.get() < now - LOCK_AFTER_SECS);
        if !lapsed {
            return Ok(());
        }
        let master = svc.current_master().await?;
        let locked = lock_rows(&svc.dbs.accounts, &master, &read.row, now)
            .await
            .map_err(db_err)?;
        if !locked {
            return Ok(());
        }
    }
    // the lock's own hold (K1-1): an operator's freeze or a lockdown under it holds on
    drives::change_bucket(svc, &f.bucket, UnixSecs::new(now), |_, holds| {
        holds.hold(azlin_proto::control::ReadOnlyWhy::Archived)
    })
    .await
}

/// The drive row's lock (MAC'd, a compare-and-set on the version read), its archive row and its
/// log line in one transaction: all of them, or none when the drive changed meanwhile (it was paid:
/// its period moved). Whether it locked.
async fn lock_rows<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    row: &rowsig::DriveRow,
    now: i64,
) -> Result<bool, HranaError> {
    let (drive, bucket) = (row.fields.id.as_str(), row.fields.bucket.as_str());
    let period_until = row.fields.period_until.map_or(0, |p| p.get());
    let locked_at = period_until + LOCK_AFTER_SECS;
    let detail = format!(
        "unpaid since {}: locked on {} and its files are moved to one offline copy; paying restores them (its owner proves the drive is theirs first)",
        azlin_proto::time::rfc3339(period_until),
        azlin_proto::time::rfc3339(locked_at),
    );
    let (_, lock) = row.step(master, |f| f.status = ARCHIVED.into());
    let stmts = [
        lock,
        Stmt::new(
            "insert or ignore into drive_archives(drive, bucket, locked_at, period_until, state) select ?, ?, ?, ?, 'locked' where changes() = 1",
            args![drive, bucket, locked_at, period_until],
        ),
        logged_if_changed(drive, now, "archived", &detail),
    ];
    let rows = db.transaction(&stmts).await?;
    Ok(rows.first().map_or(0, |r| r.affected_rows) == 1)
}

/// A line in the drive's log by the policy, written only when the statement before it in the
/// same transaction changed a row: a step taken twice at once is logged once.
pub(crate) fn logged_if_changed(drive: &str, now: i64, action: &str, detail: &str) -> Stmt {
    Stmt::new(
        "insert into lockdown_log(drive, at, action, authorized_by, detail) select ?, ?, ?, ?, ? where changes() = 1",
        args![drive, now, action, "policy", detail],
    )
}

// ---- paying for a locked drive ---------------------------------------------------------------

/// Adds `period` to a drive's period (WO-1: the drive's row is MAC'd, so the sum is made here on the
/// row as it was read and written with a compare-and-set on its version, not by the database on the
/// row as it stands). A locked drive's days count from its old period end, so the time it was kept
/// unpaid is paid first, and it stays locked; any other drive's count from `tomorrow` when its period
/// ran out, and it is open again. The same arithmetic as the statement it replaced, which a test runs
/// beside it in SQLite.
pub fn add_period(f: &mut rowsig::DriveFields, tomorrow: i64, period: azlin_proto::units::Secs) {
    let current = f.period_until.map_or(0, |t| t.get());
    let locked = is_locked(&f.status);
    let from = if locked {
        current
    } else {
        current.max(tomorrow)
    };
    f.period_until = Some(drives::entitlement::day(
        from.saturating_add(period.to_i64()),
    ));
    if !locked {
        f.status = "active".into();
    }
}

/// Whether a payment may go to `drive` now: a locked drive comes back only to its owner, so the
/// owner's proof comes first. Refused with `archive_proof_required` (403) before anything is
/// spent.
pub async fn may_pay<H: HttpPost>(svc: &Service<H>, drive: &Drive) -> Result<(), Response> {
    if !is_locked(&drive.status) {
        return Ok(());
    }
    let archive = current(&svc.dbs.accounts, &drive.id)
        .await
        .map_err(db_err)?;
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
    let archive = current(&svc.dbs.accounts, id).await.map_err(db_err)?;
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
        let keys = svc.signer(UnixSecs::new(now)).await?;
        let held = svc.verifying_masters(now).await?;
        let opened = reopen(
            &svc.dbs.accounts,
            &svc.dbs.ctl,
            keys.signer(),
            drives::entitlement::macs(svc, &held),
            &Reopen {
                drive: &drive.id,
                bucket: &drive.bucket,
                period_until,
                pay_through: pay_through(a.locked_at),
                locked_at: a.locked_at,
                live: true,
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
    // the drive row decides (MAC'd, a compare-and-set on the version the checks above read): the log
    // line only with it, the archive row's request day only once
    let master = svc.current_master().await?;
    let (_, pending) = drive
        .row()
        .step(&master, |f| f.status = RESTORE_PENDING.into());
    let stmts = [
        pending,
        logged_if_changed(id, now, "restore_pending", &detail),
        Stmt::new(
            "update drive_archives set state = 'restore_pending', restore_requested_at = ? where drive = ? and locked_at = ? and state = 'locked'",
            args![day, id, a.locked_at],
        ),
    ];
    svc.dbs.accounts.transaction(&stmts).await.map_err(db_err)?;
    let mut answer = wire(&drive, Some(&a));
    answer.state = ArchiveState::RestorePending;
    Ok(Some(answer))
}

/// The locked drive [`reopen`] opens: its id and bucket, its period as it stands (counted from
/// its old period end), the day that period had to reach ([`pay_through`]) and the day it was
/// locked (its archive row's key); `live`: its files never left the servers, so it opens only
/// while no `archive release-live` dropped them meanwhile (ARCH27 K2-21).
#[derive(Debug, Clone, Copy)]
pub struct Reopen<'a> {
    pub drive: &'a str,
    pub bucket: &'a str,
    pub period_until: i64,
    pub pay_through: i64,
    pub locked_at: i64,
    pub live: bool,
}

/// Opens a locked drive again, its files on the servers (they never left, or the operator
/// brought them back and checked them, `azctl archive import`): the days paid beyond its
/// `pay_through` start tomorrow ([`period_after_restore`]), the drive is active, its archive row
/// restored with who did it (`by`), its log says so, and its bucket unlocked (signed) - all in
/// one transaction (ARCH27 K3-3): never an active, paid drive whose bucket stays locked for good
/// (a run again finds the drive open and stops). Whether it opened: not when its period moved
/// meanwhile (asked again, it does), nor when its live copy was dropped meanwhile (`live`).
///
/// The drive's row is MAC'd (WO-1): it is read here, checked against `macs` and written with
/// `master`'s MAC in the same transaction, a compare-and-set on the version read - a row that moved
/// (a payment, the tick) is read again, and a row whose MAC does not verify, or that does not read at all, is an error,
/// never opened.
pub async fn reopen<'a, H: HttpPost>(
    db: &Client<H>,
    knob: &Client<H>,
    signer: impl Into<rowsig::Signer<'a>>,
    macs: rowsig::DriveMacs<'_>,
    it: &Reopen<'_>,
    by: &str,
    now: i64,
) -> Result<bool, HranaError> {
    let signer = signer.into();
    let master = signer.master;
    let tomorrow = azlin_proto::time::day_start(now) + 86_400;
    let until = period_after_restore(it.period_until, it.pay_through, tomorrow);
    let day = azlin_proto::time::day_start(now);
    let detail = format!(
        "back: its files on the servers, paid until {}",
        azlin_proto::time::rfc3339(until)
    );
    for _ in 0..rowsig::CAS_TRIES {
        let read = match azlin_proto::private::rows::read_drive(db, knob, macs, it.drive).await? {
            rowsig::DriveReading::Absent => return Ok(false),
            rowsig::DriveReading::Read(read) => read,
            // a row no reader can parse is no row to open on: the arm of one whose MAC does not verify (X-DELTA-MONEY11-1)
            rowsig::DriveReading::Unreadable(why) => {
                return Err(HranaError::Protocol(format!(
                    "drive {}: its record does not read ({why}); not opened",
                    it.drive
                )))
            }
        };
        let trust = read.row.trust(macs.held);
        if !trust.allows(read.required) {
            return Err(HranaError::Protocol(format!(
                "drive {}: its record does not verify ({trust:?}); not opened",
                it.drive
            )));
        }
        let f = &read.row.fields;
        // the drive as the caller saw it: locked, its period where it was
        if !is_locked(&f.status) || f.period_until.map(|p| p.get()) != Some(it.period_until) {
            return Ok(false);
        }
        let (_, open) = read.row.step(master, |f| {
            f.status = "active".into();
            f.period_until = Some(drives::entitlement::day(until));
        });
        let mut with = Tx::new();
        with.cas(open, drives::entitlement::MOVED);
        if it.live {
            with.check(
                Check::Exists(
                    "select 1 from drive_archives where drive = ? and locked_at = ? and released_at is null".into(),
                    args![it.drive, it.locked_at],
                ),
                "its live copy was dropped meanwhile",
            );
        }
        with.extend([
            Stmt::new(
                "update drive_archives set state = 'restored', restored_at = ?, restored_by = ? where drive = ? and locked_at = ?",
                args![day, by, it.drive, it.locked_at],
            ),
            azlin_proto::private::stmts::lockdown_log(it.drive, now, "archive_restored", by, Some(&detail)),
            crate::ending::moved(
                it.drive,
                drives::entitlement::day(it.period_until),
                drives::entitlement::day(until),
                drives::entitlement::day(tomorrow),
            ),
        ]);
        // the lock's hold and the unpaid one lifted (it is paid): an operator's freeze or a lockdown
        // holds on (K1-1)
        let unlock = |_: &mut azlin_proto::control::Bucket,
                      holds: &mut azlin_proto::control::Holds| {
            holds.lift(azlin_proto::control::ReadOnlyWhy::Archived);
            holds.lift(azlin_proto::control::ReadOnlyWhy::Unpaid);
        };
        match rowsig::update_bucket_with(db, signer, it.bucket, &with, unlock).await? {
            rowsig::BucketWrite::Written { .. } => return Ok(true),
            // the drive moved after the read: judged again
            rowsig::BucketWrite::Refused(why) if why == drives::entitlement::MOVED => {}
            rowsig::BucketWrite::Refused(_) => return Ok(false),
            rowsig::BucketWrite::NoBucket => {
                return Err(HranaError::Protocol(format!("no bucket {}", it.bucket)))
            }
        }
    }
    Err(rowsig::conflict(&format!("drive {}", it.drive)))
}

// ---- the owner's proof ----------------------------------------------------------------------

/// What a challenge's MAC covers: its drive, its expiry and its random part.
fn challenge_msg(drive: &str, expires: i64, nonce: &str) -> Vec<u8> {
    rowsig::Msg::new("archive_challenge")
        .text(drive)
        .int(expires)
        .text(nonce)
        .bytes()
}

/// The nonce and the expiry of `c` when it is a challenge of this server for `drive`, still
/// good at `now`.
fn challenge_parts(held: &[MasterKey], drive: &str, c: &str, now: i64) -> Option<(String, i64)> {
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
        .then(|| (nonce.to_string(), expires))
}

/// `POST /v1/drives/{id}/archive/challenge` (the drive token): the nonce and the expiry the
/// owner's [`archive_statement`] names, and `ac1.<drive>.<expires>.<nonce>.<mac>` to send back
/// with the proof, good for [`ARCHIVE_CHALLENGE_SECS`]. Nothing is stored: a token master's MAC
/// makes it this server's and this drive's, and [`proof`] counts its nonce once.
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
        return Err(refused(
            ArchiveRefusal::NotArchived,
            "the drive is not locked",
        ));
    }
    let held = svc.config().masters();
    let master = crate::pick_master(&held, &[])
        .ok_or_else(|| Response::error(500, "internal", "no token master"))?;
    let expires = now + ARCHIVE_CHALLENGE_SECS;
    let nonce = azlin_proto::b64url(&azlin_proto::random_vec(18));
    let mac = rowsig::row_mac(&master, &challenge_msg(id, expires, &nonce));
    let answer = ArchiveChallenge {
        challenge: format!("ac1.{id}.{expires}.{nonce}.{mac}"),
        nonce,
        expires_at: Rfc3339::from_unix(expires),
    };
    Ok(Response::answer(200, &answer))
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

/// A device key of a drive as a proof needs it.
struct DeviceKey {
    id: String,
    pubkey: String,
    /// A token master MAC'd it (a key a database writer planted proves nothing).
    verified: bool,
}

/// The device keys of `drive` whose devices are still its devices (their token family not
/// revoked).
async fn device_keys<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    now: i64,
) -> Result<Vec<DeviceKey>, Response> {
    let sql = "select k.id, k.drive, k.family, k.pubkey, k.mac from device_keys k join drive_tokens t on t.family = k.family and t.drive = k.drive where k.drive = ? and t.revoked_at is null order by k.id";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![drive])
        .await
        .map_err(db_err)?;
    let held = svc.verifying_masters(now).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let (id, family, pubkey) = (r.str("id"), r.str("family"), r.str("pubkey"));
            let msg = device_key_msg(&id, drive, &family, &pubkey);
            DeviceKey {
                verified: rowsig::mac_ok(&held, &msg, r.opt_str("mac").as_deref()),
                id,
                pubkey,
            }
        })
        .collect())
}

/// The key of the drive's owner that signed `msg`: one of its recovery keys (checked as every
/// recovery key's signature is, [`recovery::verify_signer`]), else one of its device keys. A
/// `wanted` id names which (`rk_...` a recovery key, `dk_...` a device key). The key's name as
/// the archive row keeps it (`recovery_key:<id>`, `device_key:<id>`).
async fn owner_signer<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    msg: &[u8],
    sig: &str,
    wanted: Option<&str>,
    now: i64,
) -> Result<String, Response> {
    let wants_device = wanted.is_some_and(|id| id.starts_with("dk_"));
    let mut has_recovery = true;
    if !wants_device {
        match recovery::verify_signer(svc, drive, msg, sig, wanted, now).await {
            Ok(key) => return Ok(format!("recovery_key:{}", key.id)),
            Err(r) if r.status == 400 => has_recovery = false,
            // no recovery key signed it: one of its device keys may have, unless one was named
            Err(r) if r.status == 401 && wanted.is_none() => {}
            Err(r) => return Err(signer_refused(r)),
        }
    }
    let devices = device_keys(svc, &drive.id, now).await?;
    if devices.is_empty() && !has_recovery {
        let why = "the drive has no recovery key and no device key: nothing can prove whose it is";
        return Err(refused(ArchiveRefusal::NoKey, why));
    }
    let signer = devices
        .into_iter()
        .filter(|k| wanted.is_none_or(|w| w == k.id))
        .find(|k| keys::ed::verify_b64(&k.pubkey, msg, sig).is_ok())
        .ok_or_else(|| {
            refused(
                ArchiveRefusal::BadSignature,
                "no key of the drive signed this statement",
            )
        })?;
    if !signer.verified {
        let why = "the key is not verified yet; ask again later";
        return Err(refused(ArchiveRefusal::NotVerified, why));
    }
    Ok(format!("device_key:{}", signer.id))
}

/// A refusal of the one signature check (recovery.rs) in the contract's words for a proof.
fn signer_refused(r: Response) -> Response {
    match r.status {
        400 => refused(
            ArchiveRefusal::NoKey,
            "the drive has no recovery key: nothing can prove whose it is",
        ),
        401 => refused(
            ArchiveRefusal::BadSignature,
            "no key of the drive signed this statement",
        ),
        503 => refused(
            ArchiveRefusal::NotVerified,
            "the key is not verified yet; ask again later",
        ),
        _ => r,
    }
}

/// The months of a paid checkout a proof names that pay a locked drive's debt now: as many as
/// the drive still owes ([`months_owed`]) of those not issued as period tokens yet.
struct Credit {
    checkout_id: String,
    /// The checkout's issued months when it was read (the credit is compared against it).
    issued: i64,
    /// The same as both databases have it ([`money_seal`]).
    noted: money_seal::Issued,
    /// What this credit is counted as there.
    request: String,
    take: i64,
}

/// What the paid checkout `checkout_id` can pay `drive` (locked as `archive` says), or why it
/// cannot: not paid (409 `checkout_not_paid`), another tier (409 `checkout_other_tier`). Only
/// reads: a refused proof spends nothing.
async fn checkout_credit<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    archive: &Archive,
    checkout_id: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<Credit, Response> {
    let now = now.get();
    let rows = svc
        .dbs
        .biz
        .query(
            "select status, tier, months, tokens_issued, issue_key_hash, approved_at, recurring, amount_cents, currency, ladder_version, mac from checkouts where id = ?",
            args![checkout_id],
        )
        .await
        .map_err(db_err)?;
    let Some(c) = rows.first() else {
        return Err(refused(ArchiveRefusal::CheckoutNotPaid, "no such checkout"));
    };
    if c.text("status").map_err(crate::row_err)? != "approved" {
        return Err(refused(
            ArchiveRefusal::CheckoutNotPaid,
            "the checkout is not paid",
        ));
    }
    if c.text("tier").map_err(crate::row_err)? != drive.tier {
        let why = "the checkout is of another tier: a locked drive comes back in its own";
        return Err(refused(ArchiveRefusal::CheckoutOtherTier, why));
    }
    let sale = money_seal::Sale::of(checkout_id, &c);
    money_seal::check(
        svc,
        "a checkout that pays for a locked drive",
        &sale.msg(),
        c.opt_str("mac").as_deref(),
        UnixSecs::new(now),
    )
    .await?;
    let in_row = c.int("tokens_issued").map_err(crate::row_err)?;
    // a proof that was cut after its months were counted in the other database goes on: for the same drive, the same
    // time it was locked and the same row it is the same request. A later lock is another one, and pays again
    let request = azlin_proto::hex(&azlin_proto::sha256(
        format!(
            "archive credit v2:{}:{}:{in_row}",
            drive.id, archive.locked_at
        )
        .as_bytes(),
    ));
    let noted = money_seal::issued(svc, checkout_id, in_row).await?;
    if noted.stopped {
        return Err(refused(
            ArchiveRefusal::CheckoutNotPaid,
            "the payment was taken back",
        ));
    }
    let owed = i64::from(months_owed(
        drive.period_until.unwrap_or(0),
        pay_through(archive.locked_at),
    ));
    let take = owed
        .min(c.int("months").map_err(crate::row_err)? - noted.before(&request))
        .max(0);
    Ok(Credit {
        checkout_id: checkout_id.to_string(),
        issued: in_row,
        noted,
        request,
        take,
    })
}

/// The credit paid in: the checkout's issued months move on by it (those months come as no
/// period token any more), the drive's period moves on from its old end, its log says how many
/// months of a payment were credited - never which payment (D37). One transaction, the
/// checkout's count compared and the drive's row (MAC'd, WO-1) compared on its version: a checkout
/// that changed meanwhile credits nothing (503: prove it again); a drive that moved is read again.
/// The months credited.
async fn pay_in<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    credit: &Credit,
    now: i64,
) -> Result<i64, Response> {
    if credit.take == 0 {
        return Ok(0);
    }
    let detail = format!(
        "{} month(s) of a payment credited to the time it was kept",
        credit.take
    );
    let again = || {
        let why = "the payment or the drive changed meanwhile; prove it again";
        Response::error(503, "try_again", why)
    };
    const CHECKOUT_MOVED: &str = "the checkout changed meanwhile";
    // the months are gone in the other database first
    if !money_seal::count(
        svc,
        &credit.checkout_id,
        &credit.request,
        credit.take,
        &credit.noted,
    )
    .await?
    {
        return Err(again());
    }
    for _ in 0..rowsig::CAS_TRIES {
        let Some(read) =
            drives::entitlement::read(svc, drive, drives::entitlement::day(now)).await?
        else {
            return Err(again());
        };
        // only a locked drive is credited from its old end
        if !is_locked(&read.row.fields.status) {
            return Err(again());
        }
        let master = svc.current_master().await?;
        let (_, step) = read.row.step(&master, |f| {
            let from = f.period_until.map_or(0, |p| p.get());
            let to = from.saturating_add(credit.take * INSTALMENT_SECS);
            f.period_until = Some(drives::entitlement::day(to));
        });
        let mut tx = Tx::new();
        tx.cas(
            Stmt::new(
                "update checkouts set tokens_issued = tokens_issued + ? where id = ? and status = 'approved' and tokens_issued = ?",
                args![credit.take, credit.checkout_id.clone(), credit.issued],
            ),
            CHECKOUT_MOVED,
        );
        tx.cas(step, drives::entitlement::MOVED);
        tx.push(logged_if_changed(drive, now, "archive_paid", &detail));
        match svc.dbs.biz.commit(&tx).await {
            Ok(_) => return Ok(credit.take),
            Err(TxError::Refused(why)) if why == drives::entitlement::MOVED => {}
            Err(TxError::Refused(_)) => return Err(again()),
            Err(TxError::Failed(e)) => return Err(db_err(e)),
        }
    }
    Err(again())
}

/// `POST /v1/drives/{id}/archive/proof` (the drive token, an [`ArchiveProof`]): one of the
/// drive's recovery keys or device keys signed the [`archive_statement`] of a [`challenge`] -
/// its purpose, this drive, the challenge's nonce and expiry, and the paid checkout it unlocks
/// ([`owner_signer`]). Refused: a drive
/// that is not locked (409), a challenge that is not this server's for this drive or ran out
/// (401), a statement no key of the drive signed - a wrong key, or any line that differs (401),
/// a drive without any key (403: it cannot be brought back), a key no token master MAC'd (503),
/// a checkout not paid or of another tier (409), a nonce counted before (409). Everything is
/// checked before the nonce is counted, so a refusal spends nothing. Proven, the drive's archive
/// row and log say so; the checkout's months pay what the drive owes; and the drive comes back
/// when it is paid ([`restore_due`]).
pub async fn proof<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: i64) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let (_, member) = drives::authenticate_read(svc, id, req, now).await?;
    drives::not_pending(&drive, &member)?;
    if !is_locked(&drive.status) {
        return Err(refused(
            ArchiveRefusal::NotArchived,
            "the drive is not locked",
        ));
    }
    let Ok(given) = serde_json::from_value::<ArchiveProof>(req.json()) else {
        let why = "{\"challenge\", \"checkout_id\"?, \"key_id\"?, \"signature\"}";
        return Err(refused(ArchiveRefusal::BadRequest, why));
    };
    let held = svc.config().masters();
    let Some((nonce, expires)) = challenge_parts(&held, id, &given.challenge, now) else {
        let why = "a challenge of POST /v1/drives/{id}/archive/challenge, at most 5 minutes old";
        return Err(refused(ArchiveRefusal::BadChallenge, why));
    };
    let statement = archive_statement(id, &nonce, expires, given.checkout_id.as_deref());
    let key_name = owner_signer(
        svc,
        &drive,
        statement.as_bytes(),
        &given.signature,
        given.key_id.as_deref(),
        now,
    )
    .await?;
    let Some(a) = current(&svc.dbs.accounts, id).await.map_err(db_err)? else {
        let why = "the drive's archive is not recorded yet; try again";
        return Err(Response::error(503, "try_again", why));
    };
    let credit = match given.checkout_id.as_deref() {
        Some(checkout_id) => {
            Some(checkout_credit(svc, &drive, &a, checkout_id, UnixSecs::new(now)).await?)
        }
        None => None,
    };
    // the nonce counts once: a captured proof, sent again, proves nothing again
    drives::recovery_nonce_once(svc, id, &nonce)
        .await
        .map_err(|r| {
            if r.status == 409 {
                refused(
                    ArchiveRefusal::ChallengeUsed,
                    "this challenge was answered before",
                )
            } else {
                r
            }
        })?;
    let day = azlin_proto::time::day_start(now);
    let detail = format!("proved by {key_name}");
    // the proof and its line are one transaction (REVIEW28 X-AR1-14): the line is the drive's
    // visible history, and a proof recorded without it - or a line for a proof never recorded -
    // would tell the owner and the operator two different things
    svc.dbs.accounts
        .transaction(&[
            Stmt::new(
                "update drive_archives set proof_at = ?, proof_key = ? where drive = ? and locked_at = ?",
                args![day, key_name, id, a.locked_at],
            ),
            azlin_proto::private::stmts::lockdown_log(id, now, "archive_proof", &member, Some(&detail)),
        ])
        .await
        .map_err(db_err)?;
    if let Some(credit) = &credit {
        pay_in(svc, id, credit, now).await?;
    }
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
/// device's Ed25519 key for the drive, with its signature over [`device_key_statement`] (the
/// device holds the private half). AzDrive sends it once the device holds the drive - it joined
/// it, set up its encryption or unlocked it. The key proves ownership for a restore of the
/// locked drive ([`proof`]) as long as the device's token family is not revoked - and for
/// nothing else: device keys are no recovery keys, so a recovery lockdown or a change of the
/// recovery keys never takes one. Taken only while the drive is open, so no key can be added
/// once the drive is locked; at most [`drives::DEVICES_MAX`] per drive. The same key again
/// answers its id; 201 a new one.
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
    let statement = device_key_statement(id, &given.public_key);
    keys::ed::verify_b64(&given.public_key, statement.as_bytes(), &given.signature).map_err(
        |_| {
            Response::error(
                401,
                "bad_signature",
                "the key did not sign its registration",
            )
        },
    )?;
    let pubkey = azlin_proto::b64(vk.as_bytes());
    let found = svc
        .dbs
        .accounts
        .query(
            "select id from device_keys where drive = ? and pubkey = ?",
            args![id, pubkey.clone()],
        )
        .await
        .map_err(db_err)?;
    if let Some(r) = found.first() {
        return Ok(Response::answer(
            200,
            &DeviceKeyAnswer {
                key_id: r.str("id"),
            },
        ));
    }
    let key_id = format!(
        "dk_{}",
        azlin_proto::b32(&azlin_proto::random_vec(10)).to_ascii_lowercase()
    );
    let master = svc.current_master().await?;
    let mac = rowsig::row_mac(&master, &device_key_msg(&key_id, id, &family, &pubkey));
    let day = azlin_proto::time::day_start(now);
    // the limit counted with the insert (REVIEW28 T1-4): the key just written is one of the
    // count, so registrations at once never make one key too many
    let mut tx = Tx::new();
    tx.push(Stmt::new(
        "insert into device_keys(id, drive, family, pubkey, created_at, mac) values(?, ?, ?, ?, ?, ?)",
        args![key_id.clone(), id, family, pubkey, day, mac],
    ))
    .check(
        Check::Exists(
            "select 1 where (select count(*) from device_keys where drive = ?) <= ?".into(),
            args![id, drives::DEVICES_MAX],
        ),
        DEVICE_KEYS_FULL,
    );
    match svc.dbs.accounts.commit(&tx).await {
        Ok(_) => {}
        Err(TxError::Refused(why)) if why == DEVICE_KEYS_FULL => {
            let why = "this drive holds as many device keys as it may";
            return Err(Response::error(409, "too_many_keys", why));
        }
        Err(e) => return Err(crate::tx_err(e)),
    }
    Ok(Response::answer(201, &DeviceKeyAnswer { key_id }))
}

#[cfg(test)]
#[path = "tests/expiry_tests.rs"]
mod expiry_tests;

#[cfg(test)]
#[path = "tests/archive_tests.rs"]
mod tests;
