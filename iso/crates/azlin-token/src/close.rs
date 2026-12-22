//! Closing a drive: its owner wants everything erased (the contract is `azlin_contract::ClosingWire`; what the law
//! asks of it is planning/architecture.md 5.17).
//!
//! 1. **Asked** ([`close`]): signed by a recovery key of the drive, for a drive token alone sits on every device. The
//!    drive cools off for 14 days: its bucket is read-only for [`ReadOnlyWhy::Closing`], every device sees it, and
//!    any of them calls it off ([`cancel`]).
//! 2. **Erased** ([`tick`]): the bucket is marked deleted at a time that lets the leader purge every version at once,
//!    and every credential is cut. Three days later the drive's rows go ([`forget`]) and the drive is `retired`.
//! 3. What stays: the closing's own row (the receipt, three days, no name), the redeemed tokens without their drive, and
//!    the payment side, which the books need and which never named a drive (D37).
//!
//! Nothing else closes a drive. One that is not paid for waits in offline storage until its owner comes back
//! (`archive.rs`); when its owner closes it, somebody has to erase the disk by hand ([`ClosingState::OfflineCopyLeft`]).
//!
//! **Somebody who can write the databases** must not get a drive erased. The closing's row carries a master's MAC and the
//! bucket's row a signature, so he cannot make either. He could put back real ones from while a closing ran that was
//! called off since. So nothing is erased
//! - unless the bucket's row still says `closing`, and only the owner's signed request sets that hold;
//! - by rows that are put back in both databases: lifting the hold raises the bucket's version by a big step
//!   ([`rowsig::HOLD_LIFTED_STEP`]), and a server takes no row older than the newest it saw;
//! - later than two days after the day the closing names: then the owner asks again, or calls it off.

use azlin_contract::{
    close_cancel_message, close_message, ClosingState, ClosingWire, ReadOnlyWhy, Rfc3339,
};
use azlin_contract::{CLOSE_COOL_OFF_SECS, CLOSE_ERASE_SECS};
use azlin_proto::args;
use azlin_proto::control::rows::row_sig;
use azlin_proto::control::{Bucket, Holds};
use azlin_proto::hrana::{HttpPost, Row, Stmt, Tx};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{self, mac_ok, row_mac, BucketRow, Msg};
use azlin_proto::units::{Secs, UnixSecs, WorkerClock};

use crate::drives::{self, Drive};
use crate::{db_err, log_err, recovery, ApiResult, Request, Response, Service};

const DAY: i64 = 86_400;

/// A time on the clock of the token server.
type Now = UnixSecs<WorkerClock>;

/// How long after a call-off its bucket is brought in line again, when the first try failed.
const FOLLOW_SECS: Secs = Secs::hours(48);

/// How long after its day a closing may still begin to erase: a server that was down for a day, and no longer.
const LATE_SECS: Secs = Secs::hours(48);

/// A row of `drive_closings`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Closing {
    drive: String,
    bucket: String,
    receipt: String,
    state: ClosingState,
    asked_at: Now,
    erase_at: Now,
    erased_at: Option<Now>,
    /// The day of its last change of state.
    changed_at: Now,
    /// Which key signed it.
    proof: String,
}

impl Closing {
    fn of(r: &Row<'_>) -> Closing {
        Closing {
            drive: r.str("drive"),
            bucket: r.str("bucket"),
            receipt: r.str("receipt"),
            state: ClosingState::from_wire(&r.str("state")),
            asked_at: Now::new(r.i64("asked_at")),
            erase_at: Now::new(r.i64("erase_at")),
            erased_at: r.opt_i64("erased_at").map(Now::new),
            changed_at: Now::new(r.i64("changed_at")),
            proof: r.str("proof_key"),
        }
    }

    fn msg(&self) -> Vec<u8> {
        Msg::new("drive_closings")
            .text(&self.drive)
            .text(&self.bucket)
            .text(&self.receipt)
            .text(self.state.as_str())
            .int(self.asked_at.get())
            .int(self.erase_at.get())
            .opt_int(self.erased_at.map(Now::get))
            .int(self.changed_at.get())
            .text(&self.proof)
            .bytes()
    }

    fn wire(&self) -> ClosingWire {
        ClosingWire {
            receipt: self.receipt.clone(),
            state: self.state,
            erase_at: Rfc3339::from_unix(self.erase_at.get()),
            erased_at: self.erased_at.map(|at| Rfc3339::from_unix(at.get())),
        }
    }

    /// Its day passed and nothing was erased in the two days after it: it never erases anything any more.
    fn missed(&self, now: Now) -> bool {
        self.state == ClosingState::CoolingOff && now >= self.erase_at.plus(LATE_SECS)
    }

    /// Whether it can still be called off at `now`.
    fn cools_off(&self, now: Now) -> bool {
        self.state == ClosingState::CoolingOff && (now < self.erase_at || self.missed(now))
    }

    /// The row as an insert, in place of an older closing of the drive.
    fn insert(&self, master: &MasterKey) -> Stmt {
        Stmt::new(
            "insert or replace into drive_closings(drive, bucket, receipt, state, asked_at, erase_at, erased_at, changed_at, proof_key, mac) values(?,?,?,?,?,?,?,?,?,?)",
            args![
                self.drive.clone(),
                self.bucket.clone(),
                self.receipt.clone(),
                self.state.as_str(),
                self.asked_at.get(),
                self.erase_at.get(),
                self.erased_at.map(Now::get),
                self.changed_at.get(),
                self.proof.clone(),
                row_mac(master, &self.msg())
            ],
        )
    }

    /// The row in `state` from today on, while it is still in the state it was read in.
    fn to(&self, master: &MasterKey, state: ClosingState, now: Now) -> (Closing, Stmt) {
        let today = Now::new(azlin_proto::time::day_start(now.get()));
        let next = Closing {
            state,
            changed_at: today,
            erased_at: matches!(state, ClosingState::Erased).then_some(today),
            ..self.clone()
        };
        let step = Stmt::new(
            "update drive_closings set state = ?, erased_at = ?, changed_at = ?, mac = ? where drive = ? and receipt = ? and state = ?",
            args![
                state.as_str(),
                next.erased_at.map(Now::get),
                today.get(),
                row_mac(master, &next.msg()),
                self.drive.clone(),
                self.receipt.clone(),
                self.state.as_str()
            ],
        );
        (next, step)
    }
}

/// The drive of a closing's row, and what its seal covers ([`crate::money_seal::reseal`]).
pub(crate) fn sealed_text(r: &Row<'_>) -> (String, Vec<u8>) {
    let closing = Closing::of(r);
    (closing.drive.clone(), closing.msg())
}

/// The closing of a query's first row, when a master of ours made it. A row that somebody else made is none, and the log
/// says so.
async fn read<H: HttpPost>(
    svc: &Service<H>,
    sql: &str,
    by: &str,
    now: Now,
) -> Result<Option<Closing>, Response> {
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![by])
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    Ok(checked(&svc.verifying_masters(now.get()).await?, &r))
}

fn checked(masters: &[MasterKey], r: &Row<'_>) -> Option<Closing> {
    let closing = Closing::of(r);
    if mac_ok(masters, &closing.msg(), r.opt_str("mac").as_deref()) {
        return Some(closing);
    }
    log_err("a closing in the database is not one this server made; it is ignored");
    None
}

const BY_DRIVE: &str = "select * from drive_closings where drive = ?";
const BY_RECEIPT: &str = "select * from drive_closings where receipt = ?";

/// The closing that the drive's info names: one that runs.
pub(crate) async fn running<H: HttpPost>(
    svc: &Service<H>,
    drive: &str,
    now: Now,
) -> Result<Option<ClosingWire>, Response> {
    let found = read(svc, BY_DRIVE, drive, now).await?;
    let runs = |c: &Closing| !matches!(c.state, ClosingState::Cancelled | ClosingState::Unknown);
    Ok(found.filter(runs).map(|c| c.wire()))
}

fn hold(on: bool) -> impl Fn(&mut Bucket, &mut Holds) {
    move |_, holds| holds.set(ReadOnlyWhy::Closing, on)
}

/// `POST /v1/drives/{id}/close {"nonce", "signature", "key_id"?}`: a recovery key signed [`close_message`]. Asked again while
/// one runs, it answers that one.
pub async fn close<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: Now) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let what = close_message(id, "");
    let signer = recovery::signed_by(
        svc,
        &drive,
        &req.json(),
        what.trim_end_matches(':'),
        now.get(),
    )
    .await?;
    if let Some(c) = read(svc, BY_DRIVE, id, now).await? {
        if matches!(c.state, ClosingState::CoolingOff | ClosingState::Erasing) && !c.missed(now) {
            // the hold of the first request, which may have failed; nothing but this request sets it
            if c.state == ClosingState::CoolingOff {
                drives::change_bucket(svc, &drive.bucket, now, hold(true)).await?;
            }
            return Ok(Response::answer(200, &c.wire()));
        }
    }
    let today = Now::new(azlin_proto::time::day_start(now.get()));
    let closing = Closing {
        drive: id.to_string(),
        bucket: drive.bucket.clone(),
        receipt: azlin_proto::random_id("cl_"),
        state: ClosingState::CoolingOff,
        asked_at: today,
        // whole days: the day it was asked does not count
        erase_at: Now::new(today.get() + DAY + CLOSE_COOL_OFF_SECS),
        erased_at: None,
        changed_at: today,
        proof: format!("recovery_key:{}", signer.id),
    };
    let master = svc.current_master().await?;
    let mut tx = Tx::new();
    tx.push(closing.insert(&master))
        .push(azlin_proto::private::stmts::lockdown_log(
            id,
            now.get(),
            "close",
            &closing.proof,
            None,
        ));
    svc.dbs.accounts.commit(&tx).await.map_err(crate::tx_err)?;
    // when this fails, the owner sees it and asks again; without the hold nothing is erased
    drives::change_bucket(svc, &drive.bucket, now, hold(true)).await?;
    Ok(Response::answer(202, &closing.wire()))
}

/// Who calls a closing off: a device of the drive, or its recovery key.
async fn may_cancel<H: HttpPost>(
    svc: &Service<H>,
    drive: &Drive,
    req: &Request,
    now: Now,
) -> Result<String, Response> {
    if req.bearer().is_some() {
        let (_, member) = drives::authenticate_read(svc, &drive.id, req, now.get()).await?;
        drives::not_pending(drive, &member)?;
        return Ok(member);
    }
    let what = close_cancel_message(&drive.id, "");
    let signer = recovery::signed_by(
        svc,
        drive,
        &req.json(),
        what.trim_end_matches(':'),
        now.get(),
    )
    .await?;
    Ok(format!("recovery_key:{}", signer.id))
}

fn not_closing() -> Response {
    Response::error(
        409,
        "not_closing",
        "no closing of this drive can be called off",
    )
}

/// `POST /v1/drives/{id}/close/cancel` (the drive token, or a recovery key's signature over [`close_cancel_message`]): the
/// drive is as it was. It only keeps what is there, so any device may do it.
pub async fn cancel<H: HttpPost>(svc: &Service<H>, id: &str, req: &Request, now: Now) -> ApiResult {
    let drive = drives::load_drive(svc, id).await?;
    let by = may_cancel(svc, &drive, req, now).await?;
    let found = read(svc, BY_DRIVE, id, now).await?;
    let master = svc.current_master().await?;
    let Some(closing) = found else {
        // no closing, and a bucket that is held for one: the row was taken away
        drives::change_bucket(svc, &drive.bucket, now, hold(false)).await?;
        return Err(not_closing());
    };
    if !closing.cools_off(now) {
        return Err(not_closing());
    }
    let (next, step) = closing.to(&master, ClosingState::Cancelled, now);
    let mut tx = Tx::new();
    tx.cas(step, CHANGED)
        .push(azlin_proto::private::stmts::lockdown_log(
            id,
            now.get(),
            "close_cancel",
            &by,
            None,
        ));
    svc.dbs.accounts.commit(&tx).await.map_err(crate::tx_err)?;
    // the tick does it when this fails
    drives::change_bucket(svc, &next.bucket, now, hold(false)).await?;
    Ok(Response::answer(200, &next.wire()))
}

const CHANGED: &str = "the closing changed meanwhile";

/// `GET /v1/closings/{receipt}`: how far it is, also when the drive is gone. The receipt is random and opens nothing.
pub async fn look<H: HttpPost>(svc: &Service<H>, receipt: &str, now: Now) -> ApiResult {
    match read(svc, BY_RECEIPT, receipt, now).await? {
        Some(c) => Ok(Response::answer(200, &c.wire())),
        None => Err(Response::error(
            404,
            "no_such_closing",
            "no closing has this receipt",
        )),
    }
}

/// The tick: every closing moves on as far as its day allows. One that fails does not hold the others back.
pub async fn tick<H: HttpPost>(svc: &Service<H>, now: Now) -> Result<(), Response> {
    let sql = "select * from drive_closings where state in ('cooling_off', 'erasing') or (state = 'cancelled' and changed_at > ?) order by drive";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![now.minus(FOLLOW_SECS).get()])
        .await
        .map_err(db_err)?;
    if rows.is_empty() {
        return Ok(());
    }
    let masters = svc.verifying_masters(now.get()).await?;
    let mut sweep = drives::Sweep::default();
    for r in rows.iter() {
        if let Some(closing) = checked(&masters, &r) {
            let done = follow(svc, closing, &masters, now).await;
            sweep.note("a closing did not go on", done);
        }
    }
    sweep.end()
}

/// The bucket's row as `ctl` has it, when a master of ours signed it.
async fn signed_bucket<H: HttpPost>(
    svc: &Service<H>,
    name: &str,
    masters: &[MasterKey],
) -> Result<Option<BucketRow>, Response> {
    let sql = "select * from buckets where name = ?";
    let rows = svc.dbs.ctl.query(sql, args![name]).await.map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let row = BucketRow::of(&r);
    Ok(rowsig::bucket_signed(masters, &row.bucket, &row_sig(r)).then_some(row))
}

async fn follow<H: HttpPost>(
    svc: &Service<H>,
    closing: Closing,
    masters: &[MasterKey],
    now: Now,
) -> Result<(), Response> {
    let Some(row) = signed_bucket(svc, &closing.bucket, masters).await? else {
        log_err("a closing drive has no bucket row that we signed; nothing is done");
        return Ok(());
    };
    let held = row.holds.has(ReadOnlyWhy::Closing);
    match closing.state {
        ClosingState::CoolingOff if now < closing.erase_at => Ok(()),
        ClosingState::CoolingOff if closing.missed(now) => {
            log_err("a closing is more than two days past its day; nothing is erased until its owner asks again");
            Ok(())
        }
        // two databases say that it is closing, or nothing is erased
        ClosingState::CoolingOff if !held => {
            log_err("a closing has come to its end and its bucket is not held for it: it was called off, or somebody put it back; nothing is erased");
            Ok(())
        }
        ClosingState::CoolingOff => {
            let master = svc.current_master().await?;
            let (next, step) = closing.to(&master, ClosingState::Erasing, now);
            let mut tx = Tx::new();
            tx.cas(step, CHANGED)
                .push(azlin_proto::private::stmts::lockdown_log(
                    &closing.drive,
                    now.get(),
                    "erase",
                    &closing.proof,
                    None,
                ));
            svc.dbs.accounts.commit(&tx).await.map_err(crate::tx_err)?;
            erase(svc, &next, now).await
        }
        ClosingState::Erasing if row.bucket.deleted_at.is_none() => erase(svc, &closing, now).await,
        ClosingState::Erasing if now.get() >= closing.erase_at.get() + CLOSE_ERASE_SECS => {
            forget(svc, &closing, now).await
        }
        ClosingState::Cancelled if held => {
            drives::change_bucket(svc, &closing.bucket, now, hold(false)).await
        }
        _ => Ok(()),
    }
}

/// The bucket marked deleted so long ago that the leader purges it now, with every version and every upload, and every
/// credential of the drive cut, in one transaction of `ctl`.
async fn erase<H: HttpPost>(svc: &Service<H>, closing: &Closing, now: Now) -> Result<(), Response> {
    let master = svc.current_master().await?;
    let mut with = Tx::new();
    with.push(drives::revocation(&master, &closing.drive, None, now));
    with.extend(
        crate::shares::received_share_revocations(&svc.dbs.ctl, &master, &closing.drive, now)
            .await
            .map_err(db_err)?,
    );
    let purged = crate::policy::BAN_PURGE_SECS.to_i64();
    let since = closing.erase_at.min(now).get() - purged - 1;
    let mark = |b: &mut Bucket, _: &mut Holds| b.deleted_at = Some(since);
    drives::change_bucket_with(svc, &closing.bucket, now, &with, mark).await?;
    Ok(())
}

/// The rows that name the drive go, three days after its files. The drive's own row stays as `retired`, without its
/// recovery key, so that its id and its bucket are never given out again.
async fn forget<H: HttpPost>(
    svc: &Service<H>,
    closing: &Closing,
    now: Now,
) -> Result<(), Response> {
    let id = closing.drive.as_str();
    let on_a_disk = svc
        .dbs
        .accounts
        .query(
            "select 1 as n from drive_archives where drive = ? and exported_at is not null limit 1",
            args![id],
        )
        .await
        .map_err(db_err)?;
    let left = !on_a_disk.is_empty();
    // the copies of rows in `ctl` first: a share or a key without its drive is nothing
    let ctl = [
        Stmt::new(
            "delete from access_keys where bucket = ?",
            args![closing.bucket.clone()],
        ),
        Stmt::new(
            "delete from share_grants where owner_drive = ? or grantee_drive = ?",
            args![id, id],
        ),
        Stmt::new(
            "delete from restore_requests where bucket = ?",
            args![closing.bucket.clone()],
        ),
        Stmt::new(
            "delete from bucket_fill where bucket = ?",
            args![closing.bucket.clone()],
        ),
    ];
    svc.dbs.ctl.transaction(&ctl).await.map_err(db_err)?;
    let master = svc.current_master().await?;
    let state = if left {
        ClosingState::OfflineCopyLeft
    } else {
        ClosingState::Erased
    };
    let (_, step) = closing.to(&master, state, now);
    let mut tx = Tx::new();
    tx.cas(step, CHANGED);
    if let Some(read) =
        drives::entitlement::read(svc, id, drives::entitlement::day(now.get())).await?
    {
        let (_, retired) = read.row.step(&master, |f| {
            f.status = "retired".into();
            f.period_until = None;
        });
        tx.cas(retired, drives::entitlement::MOVED);
    }
    tx.push(Stmt::new(
        "update drives set recovery_pubkey = null, recovery_mac = null, lockdown_at = null, lockdown_by = null, lockdown_pending_until = null where id = ?",
        args![id],
    ))
    // the spent tokens stay spent and name no drive any more
    .push(Stmt::new("update period_tokens set drive = null where drive = ?", args![id]))
    .push(Stmt::new("delete from public_links where bucket = ?", args![closing.bucket.clone()]));
    for table in [
        "drive_tokens",
        "recovery_keys",
        "recovery_nonces",
        "device_keys",
        "drive_claims",
        "drive_members",
        "drive_time",
        "lockdown_log",
        "mirror_outbox",
    ] {
        tx.push(Stmt::new(
            format!("delete from {table} where drive = ?"),
            args![id],
        ));
    }
    if !left {
        tx.push(Stmt::new(
            "delete from drive_archives where drive = ?",
            args![id],
        ));
    }
    svc.dbs.accounts.commit(&tx).await.map_err(crate::tx_err)?;
    Ok(())
}

/// The closings whose files are still on a disk in offline storage: the drive, and which disk and folder.
///
/// # Errors
///
/// The database does not answer.
pub async fn offline_copies<H: HttpPost>(
    accounts: &azlin_proto::hrana::Client<H>,
) -> Result<Vec<(String, String)>, azlin_proto::hrana::HranaError> {
    let sql = "select c.drive, a.disk_label, a.disk_path from drive_closings c join drive_archives a on a.drive = c.drive where c.state = 'offline_copy_left' and a.exported_at is not null order by c.drive";
    let rows = accounts.query(sql, vec![]).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let place = [r.opt_str("disk_label"), r.opt_str("disk_path")];
            (
                r.str("drive"),
                place.into_iter().flatten().collect::<Vec<_>>().join(" "),
            )
        })
        .collect())
}

/// The operator erased the offline copy of `drive`: the closing is at its end. `false`: no closing waits for that.
///
/// # Errors
///
/// The database does not answer, or the closing changed in between.
pub async fn offline_erased<H: HttpPost>(
    accounts: &azlin_proto::hrana::Client<H>,
    masters: &[MasterKey],
    drive: &str,
    now: Now,
) -> Result<bool, azlin_proto::hrana::HranaError> {
    let rows = accounts.query(BY_DRIVE, args![drive]).await?;
    let found = rows.first().and_then(|r| checked(masters, &r));
    let (Some(closing), Some(master)) = (found, masters.first()) else {
        return Ok(false);
    };
    if closing.state != ClosingState::OfflineCopyLeft {
        return Ok(false);
    }
    let (_, step) = closing.to(master, ClosingState::Erased, now);
    let gone = Stmt::new("delete from drive_archives where drive = ?", args![drive]);
    let done = accounts.transaction(&[step, gone]).await?;
    Ok(done.first().is_some_and(|r| r.affected_rows == 1))
}

#[cfg(test)]
#[path = "tests/close_tests.rs"]
mod close_tests;
