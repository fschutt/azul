//! The drive's entitlement on the token server's side (WO-1, REVIEW-CONTROL RC5): its tier, quota,
//! status and the day it is paid until carry a MAC ([`azlin_proto::rowsig::DriveRow`]), because they
//! decide whether the unpaid hold goes on its bucket, what a refresh answers with and how a
//! lockdown's end leaves the hold - and whoever could write the control database set a far
//! `period_until` and kept a lapsed drive writable.
//!
//! - **Writers** change the row through [`change`] (read, judge, write at the next version, all
//!   compare-and-set on the version) or, where the change belongs in a transaction of their own with
//!   other rows, build the update with [`azlin_proto::rowsig::DriveRow::step`] from a row they read
//!   ([`read`]) and push it with `Tx::cas` ([`MOVED`] its reason).
//! - **Readers** check the MAC where they act ([`read`], [`super::find_drive`]): a row that does not
//!   verify is refused (500, logged), never read as what it says, and never MAC'd again - writing a
//!   MAC over what a writer left would make the forgery genuine. A row that does not READ - a signed
//!   column a writer made a size below zero or a period that is text - is the same row: nobody
//!   vouches for it ([`check`] answers [`Checked::Unverified`] for it), so every arm that handles a
//!   forged one handles it (X-DELTA-MONEY11-1).
//! - **The tick** finds the rows no reader reaches ([`sweep`]): a plant that hides a lapsed drive from
//!   the selects of the unpaid hold is found by the MAC - or by the row not reading at all - and the
//!   drive takes the unpaid hold on its bucket meanwhile ([`hold_unverified`]) - the row itself left
//!   exactly as it is.
//! - **The requirement** that a row carries a MAC is the server's own ([`macs`]: the flag of its
//!   configuration) and the knob's row in the database can only raise it: a requirement that lives in
//!   the database it guards is no requirement, whoever writes the database deletes it
//!   (X-DELTA-SCHEMA-MONEY2-1). The flag ships on and the Worker does not start without a clear
//!   answer for it ([`crate::Config::from_settings`]); the tick's sweep says so, once a tick, when the
//!   knob requires MACs and the server's flag does not - the one state in which this protects nothing
//!   (X-DELTA-MONEY11-2).

use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::hrana::HttpPost;
use azlin_proto::master::MasterKey;
use azlin_proto::private::rows::DriveWrite;
use azlin_proto::rowsig::{
    self, DriveFields, DriveMacs, DriveRead, DriveReading, DriveRow, DriveTrust,
};
use azlin_proto::units::{ByteSize, Secs, UnixSecs, WorkerClock};

use crate::{db_err, row_err, Response, Service};

/// Why a transaction that changes a drive is refused when the drive changed after it was read.
pub(crate) const MOVED: &str = "the drive changed meanwhile";

/// The line in the log for a drive whose record cannot be acted on, for a caller that answers with
/// something else (the hold the drive's bucket takes, the retirement of a pool slot).
pub(crate) fn log_unverified(id: &str, trust: DriveTrust) {
    let why = match trust {
        DriveTrust::Forged => "its record's MAC does not verify",
        DriveTrust::Unsigned => "its record has no MAC and MACs are required",
        DriveTrust::Signed => "its record verifies",
    };
    crate::log_err(&format!("drive {id}: {why}; refused"));
}

/// The line ([`log_unverified`]) and the answer for a drive whose record cannot be acted on. The
/// drive is refused, not corrected: whoever left the row left it so.
pub(crate) fn unverified(id: &str, trust: DriveTrust) -> Response {
    log_unverified(id, trust);
    Response::error(500, "internal", "the drive's record is inconsistent")
}

/// How this server reads the drives' MACs: the generations that count and the requirement it holds OUTSIDE the control
/// database ([`crate::Config::drive_mac_required`]). The one place every reader and writer of a drive row takes the
/// requirement from, so that no row of the database it guards lowers it (X-DELTA-SCHEMA-MONEY2-1).
pub(crate) fn macs<'a, H: HttpPost>(svc: &Service<H>, held: &'a [MasterKey]) -> DriveMacs<'a> {
    DriveMacs::new(held, svc.drive_mac_required())
}

/// What the control database says about a drive that the drive's own database does not (A3 and A5 of ARCH29 9.12.2, 4PD-10): the block of the drive's bucket and the
/// rollout's knob ([`rowsig::DRIVE_MAC_REQUIRED_KEY`]).
pub(crate) struct CtlFacts {
    /// The bucket's block as its row says it; none when the drive has no bucket row (or the row has no block).
    pub block_id: Option<i64>,
    /// The knob's `(value, version, sig)`; none when the control database has no such row.
    pub knob: Option<(String, i64, Option<String>)>,
}

/// [`CtlFacts`] of the drive whose bucket is `bucket`, in ONE request of two statements to the control database: the request path gains this one round trip where the drive's
/// row used to come with both in a join. A failed read is an error, never "no bucket" and "no knob": whether a row without a MAC is believed rests on the knob.
pub(crate) async fn ctl_facts<H: HttpPost>(
    svc: &Service<H>,
    bucket: &str,
) -> Result<CtlFacts, Response> {
    let asked = [
        azlin_proto::hrana::Stmt::new(
            "select block_id from buckets where name = ?",
            azlin_proto::args![bucket],
        ),
        azlin_proto::hrana::Stmt::new(
            "select value, version, sig from node_config where key = ?",
            azlin_proto::args![rowsig::DRIVE_MAC_REQUIRED_KEY],
        ),
    ];
    let mut answers = svc
        .dbs
        .ctl
        .execute_many(&asked)
        .await
        .map_err(db_err)?
        .into_iter();
    let (Some(buckets), Some(knob)) = (answers.next(), answers.next()) else {
        return Err(Response::error(
            503,
            "try_again",
            "the control database answered short",
        ));
    };
    Ok(CtlFacts {
        block_id: buckets.first().and_then(|r| r.opt_i64("block_id")),
        knob: knob.first().and_then(|r| {
            r.opt_str("value")
                .map(|v| (v, r.i64("version"), r.opt_str("sig")))
        }),
    })
}

/// The row `row` of a select of a drive (`id, bucket, tier, quota_bytes, status, period_until,
/// version, mac`) as its MAC vouches for it, with the rollout's knob `knob` ([`ctl_facts`]): refused ([`unverified`]) when it
/// does not verify. A loader without a clock: the masters are the ones the ban beside it is checked
/// with (`Service::config`).
pub(crate) fn verified<H: HttpPost>(
    svc: &Service<H>,
    row: &azlin_proto::hrana::Row<'_>,
    knob: Option<(String, i64, Option<String>)>,
    id: &str,
) -> Result<DriveRow, Response> {
    let entitlement = DriveRow::of(row).map_err(row_err)?;
    let held = svc.config().masters();
    let trust = entitlement.trust(&held);
    if !trust.allows(rowsig::drive_mac_required_from(macs(svc, &held), knob)) {
        return Err(unverified(id, trust));
    }
    Ok(entitlement)
}

/// What a read of a drive found.
pub(crate) enum Checked {
    /// No such drive (or it is deleted).
    Gone,
    /// Its record verifies (or is unsigned while MACs are not required).
    Verified(DriveRead),
    /// Its record does not: nothing may be believed of it.
    Unverified(DriveTrust),
}

/// The drive `id`: its fields, version and MAC, and whether its MAC lets them be read as they say. A row that does not read
/// has no fields to say anything: it is [`Checked::Unverified`] as a forged one is (X-DELTA-MONEY11-1).
pub(crate) async fn check<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<Checked, Response> {
    let held = svc.verifying_masters(now.get()).await?;
    let read = match azlin_proto::private::rows::read_drive(
        &svc.dbs.accounts,
        &svc.dbs.ctl,
        macs(svc, &held),
        id,
    )
    .await
    .map_err(db_err)?
    {
        DriveReading::Absent => return Ok(Checked::Gone),
        DriveReading::Read(read) => read,
        // a signed column a writer made unreadable (a size below zero, a period that is text) is a record nobody vouches for:
        // it takes the arms a forged one takes - held, never locked, never written, never believed paid (X-DELTA-MONEY11-1)
        DriveReading::Unreadable(why) => {
            crate::log_err(&format!("drive {id}: its record does not read: {why}"));
            return Ok(Checked::Unverified(DriveTrust::Forged));
        }
    };
    let trust = read.row.trust(&held);
    // gone is what the pool's retirement made the drive - its status `retired`, as the MAC vouches for it - and never
    // what the unsigned `deleted_at` says (X-DELTA-SCHEMA-MONEY2-2)
    if trust.allows(read.required) && read.row.fields.status == "retired" {
        return Ok(Checked::Gone);
    }
    Ok(if trust.allows(read.required) {
        Checked::Verified(read)
    } else {
        Checked::Unverified(trust)
    })
}

/// [`check`] where a record that does not verify is an error ([`unverified`]): none when there is
/// no such drive.
pub(crate) async fn read<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<Option<DriveRead>, Response> {
    match check(svc, id, now).await? {
        Checked::Gone => Ok(None),
        Checked::Verified(read) => Ok(Some(read)),
        Checked::Unverified(trust) => Err(unverified(id, trust)),
    }
}

/// What a drive's entitlement says to the end of a lockdown's notice: whether the bucket keeps its
/// unpaid hold, and the check that the drive is still as it was read.
pub(crate) struct Standing {
    /// Read-only for being unpaid - or not to be believed: a record that does not verify is no
    /// payment, so the hold stays.
    pub unpaid: bool,
    /// The drive is still at the version read; none when there is no record to hold to.
    pub unchanged: Option<azlin_proto::hrana::Check>,
}

/// The drive `id`'s [`Standing`], read as its MAC vouches for it.
pub(crate) async fn standing<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<Standing, Response> {
    Ok(match check(svc, id, now).await? {
        Checked::Gone => Standing {
            unpaid: false,
            unchanged: None,
        },
        Checked::Verified(read) => Standing {
            unpaid: read.row.fields.status == "read_only",
            unchanged: Some(read.row.unchanged()),
        },
        Checked::Unverified(trust) => {
            // said in the log; the hold stays and the sweep pages
            log_unverified(id, trust);
            Standing {
                unpaid: true,
                unchanged: None,
            }
        }
    })
}

/// [`azlin_proto::private::rows::update_drive`] with the server's masters: the drive `id` changed by `change` (which
/// says whether to write) in one transaction, a compare-and-set on the version read and read again
/// when it moved. A record that does not verify is an error ([`unverified`]), never written.
pub(crate) async fn change<H: HttpPost>(
    svc: &Service<H>,
    now: UnixSecs<WorkerClock>,
    id: &str,
    change: impl Fn(&mut DriveFields) -> bool,
) -> Result<DriveWrite, Response> {
    let master = svc.current_master().await?;
    let held = svc.verifying_masters(now.get()).await?;
    let done = azlin_proto::private::rows::update_drive(
        &svc.dbs.accounts,
        &svc.dbs.ctl,
        &master,
        macs(svc, &held),
        id,
        change,
    )
    .await
    .map_err(db_err)?;
    if let DriveWrite::Unverified(trust) = &done {
        return Err(unverified(id, *trust));
    }
    Ok(done)
}

/// A time of the Worker's clock (a `period_until`, a `now`) as the typed field holds it.
pub(crate) fn day(n: i64) -> UnixSecs<WorkerClock> {
    UnixSecs::new(n)
}

/// A tier's quota as the typed field holds it (a negative one is no size: 0, which the node's
/// quota gate reads as no room).
pub(crate) fn quota(n: i64) -> ByteSize {
    ByteSize::from_i64(n).unwrap_or_default()
}

/// A drive whose record does not verify takes the unpaid hold on its bucket - the signed hold the
/// nodes enforce, the bucket named by the id (the row's own `bucket` column is the forgery's) - and
/// the row stays exactly as it is: MAC'd again it would be genuine. What the caller returns is the
/// failure that pages: the tick's error events are what the watcher counts.
pub(crate) async fn hold_unverified<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    trust: DriveTrust,
    now: UnixSecs<WorkerClock>,
) -> Response {
    let now = now.get();
    let failure = unverified(id, trust);
    let Some(bucket) = azlin_proto::control::drive_bucket(id) else {
        return failure;
    };
    // already held: not signed again every tick (a signed row is a new version)
    let held = match rowsig::read_bucket(&svc.dbs.ctl, &bucket).await {
        Ok(Some(row)) => row.holds.has(ReadOnlyWhy::Unpaid),
        Ok(None) => return failure,
        Err(e) => {
            crate::log_err(&format!(
                "drive {id}: its bucket did not read to hold it: {}",
                crate::error_code(&db_err(e))
            ));
            return failure;
        }
    };
    if !held {
        let hold = |_: &mut azlin_proto::control::Bucket,
                    holds: &mut azlin_proto::control::Holds| {
            holds.hold(ReadOnlyWhy::Unpaid)
        };
        if let Err(e) = super::change_bucket(svc, &bucket, UnixSecs::new(now), hold).await {
            crate::log_err(&format!(
                "drive {id}: the unpaid hold did not go on its bucket: {}",
                crate::error_code(&e)
            ));
        }
    }
    failure
}

/// How many drive rows a tick's slice of the table holds at most: the id space is cut by the
/// characters after `d_` into slices of about this many rows.
pub(crate) const SLICE_ROWS: i64 = 1000;
/// The tick's period, the Worker's cron (`crons` in azworker/token/wrangler.toml; the test
/// `wo_1_the_slice_period_is_the_workers_cron_period` ties the two): which slice is read follows
/// from the time, so the whole table is read over [`slices`] ticks with no state kept between them.
pub(crate) const TICK: Secs = Secs::new(300);
/// The alphabet of an id after `d_` (lowercase base32, RFC 4648), in the order a string sorts: the
/// slices are the ranges between consecutive prefixes of it, so they cover every string whatever
/// it holds (a legacy id, a test id) exactly once.
const ID_CHARS: &[u8; 32] = b"234567abcdefghijklmnopqrstuvwxyz";

/// How many slices a table of `rows` drives is read in when a slice holds `per` rows: one, then 32,
/// then 1024 (the first one and two characters of the id).
pub(crate) fn slices(rows: i64, per: i64) -> i64 {
    let per = per.max(1);
    if rows <= per {
        1
    } else if rows <= 32 * per {
        32
    } else {
        1024
    }
}

/// Where slice `n` (from 0) of `of` starts: the prefix `d_<c>` (`d_<c><c>` of 1024), none for the
/// first - it starts at the beginning of the table.
fn slice_start(n: i64, of: i64) -> Option<String> {
    if n <= 0 {
        return None;
    }
    let char_at = |i: i64| {
        usize::try_from(i.rem_euclid(32))
            .ok()
            .and_then(|k| ID_CHARS.get(k))
            .map(|&b| char::from(b))
    };
    match of {
        32 => Some(format!("d_{}", char_at(n)?)),
        1024 => Some(format!("d_{}{}", char_at(n / 32)?, char_at(n)?)),
        _ => None,
    }
}

/// The ids `[from, to)` of slice `n` of `of` (`n` taken modulo `of`): `of` is 1, 32 or 1024. The
/// first slice has no lower end and the last no upper end, so the slices cover every string once.
pub(crate) fn slice_bounds(n: i64, of: i64) -> (Option<String>, Option<String>) {
    let of = of.max(1);
    let n = n.rem_euclid(of);
    (
        slice_start(n, of),
        slice_start(n + 1, of).filter(|_| n + 1 < of),
    )
}

/// The tick's read of the drives' records (WO-1): the slice of the table that is this tick's, every
/// row checked against its MAC. A row that does not verify - or does not read at all, a column of it a size below zero or a
/// period that is text (X-DELTA-MONEY11-1) - takes the unpaid hold on its bucket
/// ([`hold_unverified`]) and is the tick's failure, once per row; rows with no MAC while MACs are
/// not required yet are counted in one line. A plant that moves a lapsed drive's period out or makes
/// it active hides the drive from the selects of the unpaid hold and the lock; the MAC does not hide it. Every row
/// is read, the retired ones the pool leaves too: a row a writer marked deleted is no row the sweep may skip
/// (X-DELTA-SCHEMA-MONEY2-2), and a signed retired row is simply one more that verifies.
/// Failures go into `out`; an error is a read that did not run.
pub(crate) async fn sweep<H: HttpPost>(
    svc: &Service<H>,
    now: UnixSecs<WorkerClock>,
    out: &mut super::Sweep,
) -> Result<(), Response> {
    sweep_in(svc, now, out, SLICE_ROWS).await
}

/// [`sweep`] with slices of `per` rows (the tests cut a small table into slices).
pub(crate) async fn sweep_in<H: HttpPost>(
    svc: &Service<H>,
    now: UnixSecs<WorkerClock>,
    out: &mut super::Sweep,
    per: i64,
) -> Result<(), Response> {
    let total = svc
        .dbs
        .accounts
        .query("select count(*) as n from drives", vec![])
        .await
        .map_err(db_err)?
        .first()
        .map(|r| r.int("n").map_err(row_err))
        .transpose()?
        .unwrap_or(0);
    let of = slices(total, per);
    let (from, to) = slice_bounds((now.get() / TICK.to_i64()) % of, of);
    let held = svc.verifying_masters(now.get()).await?;
    let required = rowsig::drive_mac_required(&svc.dbs.ctl, macs(svc, &held))
        .await
        .map_err(db_err)?;
    // the one state in which the requirement protects nothing: the database says rows must carry a MAC (the signing run set
    // its knob) and this server does not hold the requirement itself - whoever writes the database deletes the knob's row and
    // a row without a MAC is believed again (X-DELTA-MONEY11-2). Said once per tick, here, where the slice is judged
    if required && !svc.drive_mac_required() {
        crate::log_err("the database requires MACs on its drive rows (its knob is set) and this server does not hold the requirement itself (DRIVE_MAC_REQUIRED is not 1 here): a writer of the database who deletes the knob's row lowers it; set DRIVE_MAC_REQUIRED to 1 and deploy");
    }
    // the slice's bounds are arguments, an end that is none is no bound
    let sql = "select * from drives where (?1 is null or id >= ?1) and (?2 is null or id < ?2) order by id limit 5000";
    let rows = svc
        .dbs
        .accounts
        .query(sql, azlin_proto::args![from, to])
        .await
        .map_err(db_err)?;
    let mut unsigned = 0usize;
    for r in rows.iter() {
        let row = match DriveRow::of(&r) {
            Ok(row) => row,
            Err(e) => {
                // a column of the row does not read (a size below zero, a period that is text): a record nobody vouches for,
                // and for a text period the one the selects of the hold and the lock never find. It takes the unpaid hold
                // its id names, as a row whose MAC does not verify does, and is left as it is (X-DELTA-MONEY11-1). A row
                // whose id does not read names no bucket: the tick's failure is all there is for it - the limit of a
                // select by the table, as for a row a writer deleted
                let unreadable = row_err(e);
                let failure = match r.text("id") {
                    Ok(id) => hold_unverified(svc, &id, DriveTrust::Forged, now).await,
                    Err(_) => unreadable,
                };
                out.note("a drive's record does not read", Err(failure));
                continue;
            }
        };
        match row.trust(&held) {
            DriveTrust::Signed => {}
            DriveTrust::Unsigned if !required => unsigned += 1,
            trust => {
                let failure = hold_unverified(svc, &row.fields.id, trust, now).await;
                out.note("a drive's record does not verify", Err(failure));
            }
        }
    }
    if unsigned > 0 {
        crate::log_err(&format!(
            "{unsigned} drive record(s) of this slice have no MAC yet (from before the MACs): this server MACs each one it next writes, `azctl secrets anchor` requires MACs once none is left (a trial setup adopts the rest with AZLIN_ADOPT_ROWS=1; live never does)"
        ));
    }
    Ok(())
}
