//! The drive pool (D37, AZLINSEC17 F3): drives are provisioned ahead of any purchase and handed to a
//! paid checkout at approval, so no drive-side row is written when a payment is approved.
//!
//! - **Provisioning** (`tick`: the Worker's cron, the native server's 5-second loop): per tier, while
//!   fewer than [`POOL_LOW`] slots are ready, [`POOL_TARGET`] minus the ready ones are made in one
//!   transaction: bucket, drive (status `pool`), the owner's token family and its first token, and a
//!   `drive_pool` slot. Every time on those rows is the day's start; the free month is counted from
//!   the last day the drive can still be handed out ([`pool_period_until`]).
//! - **The slot is opaque**: `drive_pool(slot, tier, gen, sealed, day)`, where `sealed` is the drive id
//!   and its first token sealed under a key only the token server has ([`pool_key`], derived from the
//!   token master of generation `gen`), the slot id bound as associated data. Slots get random row ids,
//!   so neither their order nor anything in a slot says which drive it holds.
//! - **Approval** picks a slot of the tier at random ([`pick`]: it reads and opens, it writes
//!   nothing), seals the signup to the claim key (CLAIM CONTRACT v1) and takes the slot as the FIRST
//!   statement of the transaction that hands the drive out ([`Picked::claim`]: a `delete` of exactly
//!   one row, so two approvals never get one drive). The slot and the handoff are one fact: a refused
//!   transaction, a refused `BEGIN`, a lost answer or an invocation cut at any request leaves the slot
//!   where it was or the drive handed out, never a drive that was taken and is nowhere - which is why
//!   nothing is ever given back (REVIEW28 X-AR1-9, P1-1, P1-2; ARCH28 RF24). The drive stays `pool`
//!   until its first credential refresh, so a drive handed out and one still waiting look alike; the
//!   refresh is the drive's first use either way.
//! - **Retirement**: a slot older than [`POOL_MAX_AGE_DAYS`] is never handed out (its free month would
//!   be short); its drive turns `retired`, its bucket is marked deleted and purged with the deleted
//!   ones - the slot, the drive and the bucket in one transaction (REVIEW28 X-AR1-8).
//! - **An empty pool** at approval - or one none of whose slots this server can open - provisions on
//!   the spot (logged: the pool should be refilled more often); that drive is new on that day, which
//!   is what the pool exists to avoid.

use azlin_proto::control::Bucket;
use azlin_proto::hrana::{ColumnError, HttpPost, Rows, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{BucketWrite, FamilyRow};
use azlin_proto::units::UnixSecs;
use azlin_proto::{args, claim, rowsig, Secret};
use serde_json::json;

use crate::drives::{self, Drive};
use crate::{db_err, log_err, row_err, tiers, token_hash, tx_err, Response, Service};

/// Refill a tier's pool when fewer slots than this are ready.
pub const POOL_LOW: usize = 2;
/// How many ready slots a refill leaves per tier.
pub const POOL_TARGET: usize = 4;
/// A slot older than this many days is retired instead of handed out.
pub const POOL_MAX_AGE_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(7);
/// The free month (§13.4), counted from the last day a pool drive can be handed out.
pub const FREE_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(30);
/// A paid drive's first credentials start at the beginning of the approval's 6-hour slot and live
/// 12 h from then: at least 6 h after the approval, and no time finer than the slot (D37).
pub const FIRST_CREDENTIALS_SLOT_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(6 * 3600);

/// A paid drive's pick-ups (CASHBAN17): each opening of the sealed signup that claims the drive
/// gets its own token family, at most this many.
pub const CLAIMS_MAX: i64 = 3;
/// The pick-ups end this long after the first (the sealed signup's 30 days).
pub const CLAIM_WINDOW_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);

/// The claim ticket of a drive whose first token is `token`: what the sealed signup carries to
/// claim a token family of one's own (`POST /v1/drives/{id}/claim`). Derived, so the slot stays
/// as it is; only its hash is stored (`drive_claims`, made with the drive, D37).
pub fn claim_ticket(token: &str) -> String {
    azlin_proto::b64url(&blake3::derive_key(
        "azlin claim ticket v1",
        token.as_bytes(),
    ))
}

/// The sealed signup's `claim` field for a drive whose first token is `token`.
pub fn claim_fields(token: &str) -> serde_json::Value {
    json!({
        "ticket": claim_ticket(token),
        "max": CLAIMS_MAX,
        "window_days": CLAIM_WINDOW_SECS.to_i64() / 86_400,
    })
}

/// The key a pool slot is sealed with: `blake3::derive_key("azlin drive pool v1", master)` of the
/// slot's token-master generation. Only the token server (and `ctl`) hold a master.
pub fn pool_key(master: &MasterKey) -> [u8; 32] {
    blake3::derive_key("azlin drive pool v1", master.key.expose())
}

/// A slot's sealed text: the drive id and its first token under `key`, the slot id bound.
pub fn seal_slot(key: &[u8; 32], slot: &str, drive: &str, token: &str) -> String {
    let plain = json!({"drive": drive, "token": token}).to_string();
    claim::seal_secret(key, slot.as_bytes(), plain.as_bytes())
}

/// The `(drive id, first token)` of a slot.
pub fn open_slot(key: &[u8; 32], slot: &str, sealed: &str) -> Result<(String, String), String> {
    let plain = claim::open_secret(key, slot.as_bytes(), sealed).map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
    match (v["drive"].as_str(), v["token"].as_str()) {
        (Some(drive), Some(token)) => Ok((drive.to_string(), token.to_string())),
        _ => Err("a slot names a drive and a token".into()),
    }
}

/// When a paid drive's first credentials are issued (see [`FIRST_CREDENTIALS_SLOT_SECS`]).
pub fn first_credentials_at(now: i64) -> i64 {
    now.div_euclid(FIRST_CREDENTIALS_SLOT_SECS.to_i64()) * FIRST_CREDENTIALS_SLOT_SECS.to_i64()
}

/// `period_until` of a drive provisioned on `day` (days since 1970): the free month after the last
/// day it can be handed out, at a day's start.
pub fn pool_period_until(day: i64) -> i64 {
    (day + POOL_MAX_AGE_DAYS.to_i64() + 1 + FREE_DAYS.to_i64()) * 86_400
}

/// A random positive row id: a slot's place in `drive_pool` says nothing about when it was made.
pub fn random_rowid() -> i64 {
    let mut b = [0u8; 8];
    azlin_proto::random_bytes(&mut b);
    (i64::from_be_bytes(b) & i64::MAX).max(1)
}

/// A slot of the pool, as `select slot, gen, sealed ...` has it.
struct Slot {
    slot: String,
    gen: u32,
    sealed: String,
}

/// The slots `select slot, gen, sealed ...` answered. A row that does not read is an error, never
/// a slot of generation 0 that no master opens (REVIEW28 X-AR3-N7, ARCH28 RF14 step 6).
fn slots_of(rows: &Rows) -> Result<Vec<Slot>, Response> {
    rows.iter()
        .map(|r| {
            let gen = r.int("gen").map_err(row_err)?;
            let gen = u32::try_from(gen).map_err(|_| {
                row_err(ColumnError::Type {
                    col: "gen".to_string(),
                    want: "a generation number",
                    found: "a number out of range",
                })
            })?;
            Ok(Slot {
                slot: r.text("slot").map_err(row_err)?,
                gen,
                sealed: r.text("sealed").map_err(row_err)?,
            })
        })
        .collect()
}

/// The first day whose slots are still handed out.
fn oldest_ready_day(now: i64) -> i64 {
    now.div_euclid(86_400) - POOL_MAX_AGE_DAYS.to_i64()
}

/// The pool key of generation `gen`, from `masters` (the ones that count now: a slot a retired
/// generation sealed, a leaked master's, opens nothing; RCONTROL17 RC3).
fn key_of(masters: &[MasterKey], gen: u32) -> Option<[u8; 32]> {
    masters.iter().find(|m| m.gen == gen).map(pool_key)
}

/// The statement that takes a slot - the only one that does: [`Picked::claim`] makes it the first
/// statement of the transaction that hands the drive out, and [`retire`] the first of the one that
/// retires it. A slot is the single-use ticket of a pre-made drive; deleted in a request of its own,
/// outside the transaction that used the drive, it needed a compensation that could never be made
/// complete (a refused `BEGIN` read as "may have applied", a failed `COMMIT` as "undone", an
/// invocation cut between the two left no error to compensate on): REVIEW28 X-AR1-9, ARCH28 RF24.
const DELETE_SLOT: &str = "delete from drive_pool where slot = ?";

/// What the transaction that claims a slot is refused with when the slot was taken meanwhile (by
/// another approval, a voucher or [`retire`]): nothing of it was written, and the caller picks again.
pub const SLOT_TAKEN: &str = "the pool slot was taken meanwhile";

/// How many times an approval or a voucher picks again after it lost the race for a slot.
pub const PICKS_MAX: usize = 3;

/// A drive picked from the pool for a paid checkout or a voucher, not yet taken: the slot it sits in
/// is private, so the only way to use the drive is to put [`Picked::claim`] first in the
/// transaction that hands it out. Not `Clone`: one pick is one claim.
#[derive(Debug)]
pub struct Picked {
    /// The drive, as its row says now.
    pub drive: Drive,
    /// The drive's first token (the owner's family at generation 0); it goes into the sealed signup
    /// and nowhere else.
    pub token: Secret<String>,
    slot: String,
}

impl Picked {
    /// Takes the slot as the next statement of `tx`, which must be the FIRST of its transaction: a
    /// slot already taken (another approval, a voucher, a retirement, an older server's
    /// autocommit delete) refuses the commit with [`SLOT_TAKEN`] and nothing is written, so the
    /// caller picks again. Whatever else the transaction does follows it, and a transaction that
    /// does not commit leaves the slot where it was.
    pub fn claim(&self, tx: &mut Tx) {
        tx.cas(Stmt::new(DELETE_SLOT, args![self.slot.clone()]), SLOT_TAKEN);
    }
}

/// Picks a ready drive of `tier` for a paid checkout or a voucher: a slot chosen at random and
/// opened. It WRITES NOTHING - the slot is taken by the transaction that uses the drive
/// ([`Picked::claim`]) - so every way that transaction can end (refused, cut, its answer lost)
/// leaves the pool and the handoffs as they add up: ready slots plus drives named by a handoff are
/// the slots there were. An empty pool, or one none of whose slots this server can open, provisions
/// on the spot (D37 degraded); a slot whose drive is gone is passed over.
pub async fn pick<H: HttpPost>(svc: &Service<H>, tier: &str, now: i64) -> Result<Picked, Response> {
    let masters = svc.verifying_masters(now).await?;
    for round in 0..2 {
        let sql = "select slot, gen, sealed from drive_pool where tier = ? and day >= ?";
        let rows = svc
            .dbs
            .accounts
            .query(sql, args![tier, oldest_ready_day(now)])
            .await
            .map_err(db_err)?;
        let slots = slots_of(&rows)?;
        // a random slot: which one says nothing about the checkout
        let start = random_rowid() as usize % slots.len().max(1);
        for i in 0..slots.len() {
            let s = &slots[(start + i) % slots.len()];
            let opened = match key_of(&masters, s.gen) {
                Some(key) => open_slot(&key, &s.slot, &s.sealed),
                None => Err(format!("no master of gen {}", s.gen)),
            };
            let (id, token) = match opened {
                Ok(found) => found,
                Err(why) => {
                    log_err(&format!(
                        "drive pool {tier}: a slot does not open ({why}); it is left as it is"
                    ));
                    continue;
                }
            };
            match drives::find_drive(svc, &id).await? {
                Some(drive) => {
                    return Ok(Picked {
                        drive,
                        token: token.into(),
                        slot: s.slot.clone(),
                    })
                }
                None => log_err(&format!(
                    "drive pool {tier}: a slot names a drive that is gone; it is left as it is"
                )),
            }
        }
        if round == 0 {
            // D37 degraded: a drive made on the day of its approval
            log_err(&format!(
                "drive pool {tier}: nothing ready at an approval; provisioning now (refill it sooner)"
            ));
            provision(svc, tier, POOL_TARGET, now).await?;
        }
    }
    Err(Response::error(
        503,
        "no_capacity",
        "no drive is ready right now; try again",
    ))
}

/// Makes `n` drives of `tier` ahead of any purchase, in one transaction: bucket, drive (`pool`),
/// the owner's token family and member, and an opaque slot with a random row id. Every time on
/// them is the day's start.
pub async fn provision<H: HttpPost>(
    svc: &Service<H>,
    tier_id: &str,
    n: usize,
    now: i64,
) -> Result<usize, Response> {
    let (tier, quota) =
        tiers::quota_of(tier_id).ok_or_else(|| Response::error(400, "bad_tier", "unknown tier"))?;
    let (block_id, _) = drives::pick_block(svc).await?;
    let master = svc.current_master().await?;
    let key = pool_key(&master);
    let day = now.div_euclid(86_400);
    let at = day * 86_400;
    let until = pool_period_until(day);
    // no `create table` in a purchase's way: a database `schema apply` has not reached is behind
    // the code (503 and a page from the tick), REVIEW28 X-AR3-N6
    let mut stmts = Vec::new();
    for _ in 0..n {
        let id = azlin_proto::random_id("d_");
        let bucket = format!("d-{}", &id[2..]);
        let family = azlin_proto::random_id("f_");
        let token = drives::new_token(&master, &family, 0);
        let slot = azlin_proto::random_id("p_");
        let sealed = seal_slot(&key, &slot, &id, &token);
        let row = Bucket {
            name: bucket.clone(),
            block_id,
            quota_bytes: azlin_proto::units::ByteSize::from_i64(quota).unwrap_or_default(),
            read_only: false,
            canary: false,
            created_at: at,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
        };
        stmts.push(rowsig::bucket_insert(&master, &row));
        // the drive's entitlement is MAC'd from its first row (WO-1)
        let fields = rowsig::DriveFields {
            id: id.clone(),
            bucket: bucket.clone(),
            tier: tier.clone(),
            quota_bytes: drives::entitlement::quota(quota),
            status: "pool".into(),
            period_until: Some(drives::entitlement::day(until)),
            recovery_keys: rowsig::RecoveryKeys::NeverHad,
        };
        stmts.push(azlin_proto::private::rows::drive_insert(
            &master,
            &fields,
            block_id,
            drives::entitlement::day(at),
        ));
        stmts.push(crate::ending::new_drive(&id));
        // MAC'd like every family (AZLINSEC17 F25)
        let owner = FamilyRow {
            family,
            drive: id.clone(),
            member: drives::OWNER_MEMBER.into(),
            current_hash: token_hash(&token),
            generation: 0,
            used_hashes: String::new(),
            created_at: at,
            last_used_at: Some(at),
            revoked_at: None,
            current_used: false,
        };
        stmts.push(azlin_proto::private::rows::family_insert(&master, &owner));
        // each pick-up its own family later (CASHBAN17): only the ticket's hash, MAC'd
        let ticket_hash = token_hash(&claim_ticket(&token));
        let claim_mac = rowsig::row_mac(&master, &rowsig::claim_msg(&id, &ticket_hash));
        stmts.push(Stmt::new(
            "insert into drive_claims(drive, ticket_hash, claims, mac) values(?,?,0,?)",
            args![id.clone(), ticket_hash, claim_mac],
        ));
        stmts.push(Stmt::new("insert or ignore into drive_members(drive, member, role, added_at) values(?,'owner','member',?)", args![id, at]));
        stmts.push(Stmt::new(
            "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(?,?,?,?,?,?)",
            args![random_rowid(), slot, tier.clone(), master.gen, sealed, day],
        ));
    }
    svc.dbs.accounts.transaction(&stmts).await.map_err(db_err)?;
    Ok(n)
}

/// Held while this server refills its pools, one refill at a time: it ends when the refill does,
/// also when it panics or the future is dropped mid-await (a Worker invocation cut, the host's
/// timeout), which a flag set and cleared by hand around the awaits did not survive: the pools of
/// that server were never refilled again (REVIEW28 X-AR1-17, ARCH28 AR1-4's guard).
struct Running<'a>(&'a std::sync::Mutex<crate::State>);

impl<'a> Running<'a> {
    /// The guard, or none while another refill of this server runs.
    fn begin(state: &'a std::sync::Mutex<crate::State>) -> Option<Running<'a>> {
        let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
        if st.pool_refilling {
            return None;
        }
        st.pool_refilling = true;
        Some(Running(state))
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut st = self.0.lock().unwrap_or_else(|p| p.into_inner());
        st.pool_refilling = false;
    }
}

/// Keeps every tier's pool ready (from `tick`): retires the slots past [`POOL_MAX_AGE_DAYS`], then
/// refills each tier with fewer than [`POOL_LOW`] ready slots to [`POOL_TARGET`]. One refill at a
/// time per server ([`Running`]).
pub async fn ensure_pools<H: HttpPost>(svc: &Service<H>, now: i64) {
    let Some(_running) = Running::begin(&svc.state) else {
        return;
    };
    if let Err(e) = refill(svc, now).await {
        log_err(&format!("pool: {}", String::from_utf8_lossy(&e.body)));
    }
}

async fn refill<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    retire(svc, now).await?;
    let sql = "select tier, count(*) as n from drive_pool where day >= ? group by tier";
    // no `create table` in the tick's way either: the tick says a schema that is behind (REVIEW28
    // X-AR3-N6)
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![oldest_ready_day(now)])
        .await
        .map_err(db_err)?;
    // what is ready per tier, every row read as what it is
    let mut counts: Vec<(String, i64)> = Vec::new();
    for r in rows.iter() {
        counts.push((
            r.text("tier").map_err(row_err)?,
            r.int("n").map_err(row_err)?,
        ));
    }
    // the tiers new customers can buy: those of the active signed ladder
    let view = tiers::view(svc, now).await;
    let Some(ladder) = view.active(now) else {
        return Ok(());
    };
    for t in &ladder.tiers {
        // collapse-ok: a tier with no row has no slot ready, which is what its count is
        let ready = counts
            .iter()
            .find(|(tier, _)| *tier == t.id)
            .map_or(0, |(_, n)| usize::try_from(*n).unwrap_or(0));
        if ready < POOL_LOW {
            provision(svc, &t.id, POOL_TARGET - ready, now).await?;
        }
    }
    Ok(())
}

/// How many aged slots one page of [`retire`] holds.
const RETIRE_BATCH: i64 = 20;

/// How many pages one [`retire`] walks: the rest wait for the next tick.
const RETIRE_PAGES: usize = 10;

/// Why a retirement is refused when its drive is no pool drive any more.
const NOT_POOL: &str = "the drive is no pool drive any more";

/// Slots past [`POOL_MAX_AGE_DAYS`] are never handed out: their drives turn `retired` and their
/// buckets are marked deleted (a day's start), so the nodes purge them with the deleted ones. Each
/// slot is one transaction - the slot taken, the drive retired, the bucket marked - so a failure
/// strands neither a pool drive that is counted as sold nor a bucket that is never purged
/// (REVIEW28 X-AR1-8). A slot this server cannot open is left as it is: it names the drive, and
/// a server that holds its master retires it properly; deleting it here would lose the only
/// pointer to the drive. The aged slots are read in pages past the last one seen (a cursor on
/// `(day, slot)`), so slots that stay - these, a drive that is gone - never fill the batch and hide
/// the ones behind them: a page of the oldest 20 that no master opens would have been read again at
/// every tick and nothing after it ever (REVIEW28-delta MONEY-APPS-3).
async fn retire<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    let at = azlin_proto::time::day_start(now);
    let mut cursor = (i64::MIN, String::new());
    let mut page = aged_page(svc, now, &cursor).await?;
    if page.is_empty() {
        return Ok(());
    }
    let masters = svc.verifying_masters(now).await?;
    let mut left = 0usize;
    for _ in 0..RETIRE_PAGES {
        let full = page.len() as i64 >= RETIRE_BATCH;
        if let Some((day, last)) = page.last() {
            cursor = (*day, last.slot.clone());
        }
        for (_, s) in page {
            let opened =
                key_of(&masters, s.gen).and_then(|k| open_slot(&k, &s.slot, &s.sealed).ok());
            let Some((id, _)) = opened else {
                left += 1;
                continue;
            };
            // the bucket a pool drive was made with is named after it (`provision`)
            let Some(bucket) = azlin_proto::control::drive_bucket(&id) else {
                left += 1;
                continue;
            };
            retire_one(svc, &s.slot, &id, &bucket, at).await?;
        }
        if !full {
            break;
        }
        page = aged_page(svc, now, &cursor).await?;
        if page.is_empty() {
            break;
        }
    }
    if left > 0 {
        log_err(&format!(
            "drive pool: {left} aged slot(s) do not open here; left for a server that holds their master"
        ));
    }
    Ok(())
}

/// The next page of aged slots past `cursor` (`(day, slot)` of the last one seen), oldest first,
/// each with its day.
async fn aged_page<H: HttpPost>(
    svc: &Service<H>,
    now: i64,
    cursor: &(i64, String),
) -> Result<Vec<(i64, Slot)>, Response> {
    let sql = "select slot, gen, sealed, day from drive_pool where day < ? and (day > ? or (day = ? and slot > ?)) order by day, slot limit ?";
    let rows = svc
        .dbs
        .accounts
        .query(
            sql,
            args![
                oldest_ready_day(now),
                cursor.0,
                cursor.0,
                cursor.1.clone(),
                RETIRE_BATCH
            ],
        )
        .await
        .map_err(db_err)?;
    let slots = slots_of(&rows)?;
    let days = rows
        .iter()
        .map(|r| r.int("day").map_err(row_err))
        .collect::<Result<Vec<i64>, Response>>()?;
    Ok(days.into_iter().zip(slots).collect())
}

/// One aged slot, retired in one transaction: the slot taken (a `cas`: an approval, a voucher or
/// another server's retirement that took it first refuses the whole), the drive retired while it is
/// still a pool drive (its row MAC'd, a compare-and-set on the version read: WO-1), and the bucket's
/// deletion mark, signed, with them. A drive whose record does not verify is left as it is - the
/// tick's sweep of the drives' records pages it.
async fn retire_one<H: HttpPost>(
    svc: &Service<H>,
    slot: &str,
    id: &str,
    bucket: &str,
    at: i64,
) -> Result<(), Response> {
    for _ in 0..rowsig::CAS_TRIES {
        let read = match drives::entitlement::check(svc, id, drives::entitlement::day(at)).await? {
            drives::entitlement::Checked::Verified(read) => Some(read),
            drives::entitlement::Checked::Gone => None,
            drives::entitlement::Checked::Unverified(trust) => {
                drives::entitlement::log_unverified(id, trust);
                return Ok(());
            }
        };
        // handed out meanwhile (or gone): a slot nobody can use goes alone, the drive stays
        let Some(read) = read.filter(|r| r.row.fields.status == "pool") else {
            return retire_refused(svc, slot, NOT_POOL).await;
        };
        let master = svc.current_master().await?;
        let (_, retired) = read.row.step(&master, |f| f.status = "retired".into());
        let mut tx = Tx::new();
        tx.cas(Stmt::new(DELETE_SLOT, args![slot]), SLOT_TAKEN);
        tx.cas(retired, drives::entitlement::MOVED);
        tx.push(Stmt::new(
            "update drives set deleted_at = ? where id = ?",
            args![at, id],
        ));
        let written = drives::change_bucket_with(svc, bucket, UnixSecs::new(at), &tx, |b, _| {
            b.deleted_at = Some(at)
        });
        match written.await? {
            BucketWrite::Written { .. } => return Ok(()),
            // no bucket row to mark (it is the slot and the drive that make a pool drive): the rest
            // of the retirement still goes in
            BucketWrite::NoBucket => match svc.dbs.accounts.commit(&tx).await {
                Ok(_) => return Ok(()),
                Err(TxError::Refused(why)) if why == drives::entitlement::MOVED => {}
                Err(TxError::Refused(why)) => return retire_refused(svc, slot, &why).await,
                Err(e @ TxError::Failed(_)) => return Err(tx_err(e)),
            },
            // the drive moved after the read (a first refresh handed it out): judged again
            BucketWrite::Refused(why) if why == drives::entitlement::MOVED => {}
            BucketWrite::Refused(why) => return retire_refused(svc, slot, &why).await,
        }
    }
    Err(Response::error(
        503,
        "try_again",
        "a pool drive kept changing under its retirement",
    ))
}

/// A retirement a check of its transaction refused: nothing of it was written. A slot taken
/// meanwhile is its taker's. A drive that is no pool drive any more (it was handed out) has a slot
/// nobody can use: that goes alone, and the drive is left as it is.
async fn retire_refused<H: HttpPost>(
    svc: &Service<H>,
    slot: &str,
    why: &str,
) -> Result<(), Response> {
    if why == NOT_POOL {
        svc.dbs
            .accounts
            .execute(DELETE_SLOT, args![slot])
            .await
            .map_err(db_err)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn master(gen: u32, fill: u8) -> MasterKey {
        MasterKey::new(gen, [fill; 32])
    }

    #[test]
    fn a_slot_opens_with_its_generations_pool_key_and_names_its_drive_and_token() {
        let key = pool_key(&master(1, 7));
        let sealed = seal_slot(&key, "p_slot1", "d_abc", "dt_f_x.0.secret");
        let opened = open_slot(&key, "p_slot1", &sealed);
        assert_eq!(
            opened,
            Ok(("d_abc".to_string(), "dt_f_x.0.secret".to_string()))
        );
        assert!(
            !sealed.contains("d_abc") && !sealed.contains("dt_f_x"),
            "{sealed}"
        );
        let other = pool_key(&master(1, 8));
        assert!(
            open_slot(&other, "p_slot1", &sealed).is_err(),
            "another master"
        );
        assert!(open_slot(&key, "p_slot2", &sealed).is_err(), "another slot");
    }

    #[test]
    fn the_pool_key_belongs_to_the_master_of_its_generation_and_to_nothing_else() {
        let m = master(0, 7);
        let key = pool_key(&m);
        assert_ne!(&key, m.key.expose(), "not the master itself");
        assert_ne!(
            key,
            m.signing_key().to_bytes(),
            "not the generation's signing key"
        );
        assert_ne!(key, pool_key(&master(1, 9)), "each master its own");
        assert_eq!(
            key,
            pool_key(&master(0, 7)),
            "the same master, the same key"
        );
    }

    #[test]
    fn a_paid_drives_first_credentials_start_at_its_six_hour_slot_and_last_at_least_six_hours() {
        const T0: i64 = 1_791_255_600; // 2026-10-06T03:00:00Z
        let slot = FIRST_CREDENTIALS_SLOT_SECS.to_i64();
        for now in [T0, T0 + 1, T0 + 21_399, T0 + 21_600, T0 + 75_599] {
            let at = first_credentials_at(now);
            assert_eq!(at % slot, 0, "{now}: on the slot grid");
            assert!(at <= now && now - at < slot, "{now}: the approval's slot");
            let expires = at + azlin_proto::creds::TEMP_LIFETIME_SECS.to_i64();
            assert!(expires - now >= 6 * 3600, "{now}: at least 6 h left");
        }
    }

    #[test]
    fn a_pool_drive_gets_its_free_month_after_the_last_day_it_can_be_handed_out() {
        let day = 20_732; // 2026-10-06
        let until = pool_period_until(day);
        assert_eq!(until % 86_400, 0, "a day's start");
        let last_handout = (day + POOL_MAX_AGE_DAYS.to_i64() + 1) * 86_400;
        assert!(until - last_handout >= FREE_DAYS.secs().to_i64(), "{until}");
        assert!(
            until - day * 86_400 <= (FREE_DAYS.to_i64() + POOL_MAX_AGE_DAYS.to_i64() + 2) * 86_400
        );
    }

    #[test]
    fn pool_row_ids_are_random_and_positive() {
        let a = random_rowid();
        let b = random_rowid();
        assert!(a > 0 && b > 0);
        assert_ne!(a, b, "random");
    }
}
