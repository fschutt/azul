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
//! - **Approval** takes a slot of the tier at random (`delete` of exactly one row: two approvals never
//!   get one drive), opens it and seals the signup to the claim key (CLAIM CONTRACT v1). The drive
//!   stays `pool` until its first credential refresh, so a drive handed out and one still waiting look
//!   alike; the refresh is the drive's first use either way.
//! - **Retirement**: a slot older than [`POOL_MAX_AGE_DAYS`] is never handed out (its free month would
//!   be short); its drive turns `retired`, its bucket is marked deleted and purged with the deleted
//!   ones.
//! - **An empty pool** at approval provisions on the spot (logged: the pool should be refilled more
//!   often); that drive is new on that day, which is what the pool exists to avoid.

use azlin_proto::control::Bucket;
use azlin_proto::hrana::{HttpPost, Stmt};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::FamilyRow;
use azlin_proto::{args, claim, rowsig};
use serde_json::json;

use crate::drives::{self, Drive};
use crate::{db_err, log_err, tiers, token_hash, Response, Service};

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

/// A ready slot.
struct Slot {
    slot: String,
    gen: u32,
    sealed: String,
}

/// The slots `select slot, gen, sealed ...` answered.
fn slots_of(rows: Option<&azlin_proto::hrana::Rows>) -> Vec<Slot> {
    let mut out = Vec::new();
    for r in rows.into_iter().flat_map(|r| r.iter()) {
        out.push(Slot {
            slot: r.str("slot"),
            gen: r.i64("gen") as u32,
            sealed: r.str("sealed"),
        });
    }
    out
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

/// Takes a ready drive of `tier` for a paid checkout: a slot chosen at random and deleted (exactly
/// one row: no second approval gets that drive); an empty pool provisions on the spot. `(drive,
/// its first token)`.
pub async fn take<H: HttpPost>(
    svc: &Service<H>,
    tier: &str,
    now: i64,
) -> Result<(Drive, String), Response> {
    let masters = svc.verifying_masters(now).await?;
    for round in 0..2 {
        let stmts = [
            Stmt::new(crate::schema_table("drive_pool"), vec![]),
            Stmt::new(
                "select slot, gen, sealed from drive_pool where tier = ? and day >= ?",
                args![tier, oldest_ready_day(now)],
            ),
        ];
        let rows = svc.db.execute_many(&stmts).await.map_err(db_err)?;
        let slots = slots_of(rows.get(1));
        if slots.is_empty() {
            if round == 0 {
                // D37 degraded: a drive made on the day of its approval
                log_err(&format!(
                    "drive pool {tier}: empty at an approval; provisioning now (refill it sooner)"
                ));
                provision(svc, tier, POOL_TARGET, now).await?;
            }
            continue;
        }
        // a random slot: which one says nothing about the checkout
        let start = random_rowid() as usize % slots.len();
        for i in 0..slots.len() {
            let s = &slots[(start + i) % slots.len()];
            let sql = "delete from drive_pool where slot = ?";
            let taken = svc
                .db
                .execute(sql, args![s.slot.clone()])
                .await
                .map_err(db_err)?;
            if taken != 1 {
                continue; // another approval took it
            }
            let key = key_of(&masters, s.gen).ok_or_else(|| format!("no master of gen {}", s.gen));
            match key.and_then(|k| open_slot(&k, &s.slot, &s.sealed)) {
                Ok((id, token)) => return Ok((drives::load_drive(svc, &id).await?, token)),
                Err(why) => log_err(&format!(
                    "drive pool {tier}: a slot does not open ({why}); its drive stays unused"
                )),
            }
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
    let mut stmts = vec![
        Stmt::new(crate::schema_table("drive_pool"), vec![]),
        Stmt::new(crate::schema_table("drive_claims"), vec![]),
    ];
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
        stmts.push(Stmt::new("insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values(?,?,?,?,?,'pool',?,?)", args![id.clone(), bucket, block_id, tier.clone(), quota, until, at]));
        // MAC'd like every family (AZLINSEC17 F25)
        let owner = FamilyRow {
            family,
            drive: id.clone(),
            member: "owner".into(),
            current_hash: token_hash(&token),
            generation: 0,
            used_hashes: String::new(),
            created_at: at,
            last_used_at: Some(at),
            revoked_at: None,
            current_used: false,
        };
        stmts.push(rowsig::family_insert(&master, &owner));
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
    svc.db.transaction(&stmts).await.map_err(db_err)?;
    Ok(n)
}

/// Puts a drive taken for an approval that then failed back into the pool under a new slot, on
/// the day it was provisioned (so it still retires in time).
pub async fn give_back<H: HttpPost>(svc: &Service<H>, drive: &Drive, token: &str, now: i64) {
    let master = match svc.current_master().await {
        Ok(m) => m,
        Err(_) => return log_err("drive pool: a taken drive could not go back (no master)"),
    };
    let made = drive
        .period_until
        .map(|p| p.div_euclid(86_400) - POOL_MAX_AGE_DAYS.to_i64() - 1 - FREE_DAYS.to_i64())
        .unwrap_or(now.div_euclid(86_400));
    let slot = azlin_proto::random_id("p_");
    let sealed = seal_slot(&pool_key(&master), &slot, &drive.id, token);
    let sql = "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(?,?,?,?,?,?)";
    let row = args![
        random_rowid(),
        slot,
        drive.tier.clone(),
        master.gen,
        sealed,
        made
    ];
    if let Err(e) = svc.db.execute(sql, row).await {
        log_err(&format!("drive pool: a taken drive could not go back: {e}"));
    }
}

/// Keeps every tier's pool ready (from `tick`): retires the slots past [`POOL_MAX_AGE_DAYS`], then
/// refills each tier with fewer than [`POOL_LOW`] ready slots to [`POOL_TARGET`]. One refill at a
/// time per server.
pub async fn ensure_pools<H: HttpPost>(svc: &Service<H>, now: i64) {
    {
        let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        if st.pool_refilling {
            return;
        }
        st.pool_refilling = true;
    }
    if let Err(e) = refill(svc, now).await {
        log_err(&format!("pool: {}", String::from_utf8_lossy(&e.body)));
    }
    let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    st.pool_refilling = false;
}

async fn refill<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    retire(svc, now).await?;
    let stmts = [
        Stmt::new(crate::schema_table("drive_pool"), vec![]),
        Stmt::new(
            "select tier, count(*) as n from drive_pool where day >= ? group by tier",
            args![oldest_ready_day(now)],
        ),
    ];
    let rows = svc.db.execute_many(&stmts).await.map_err(db_err)?;
    let counts = rows.get(1).cloned().unwrap_or_default();
    // the tiers new customers can buy: those of the active signed ladder
    let view = tiers::view(svc, now).await;
    let Some(ladder) = view.active(now) else {
        return Ok(());
    };
    for t in &ladder.tiers {
        let row = counts.iter().find(|r| r.str("tier") == t.id);
        let ready = row.map(|r| r.i64("n").max(0) as usize).unwrap_or(0);
        if ready < POOL_LOW {
            provision(svc, &t.id, POOL_TARGET - ready, now).await?;
        }
    }
    Ok(())
}

/// Slots past [`POOL_MAX_AGE_DAYS`] are never handed out: their drives turn `retired` and their
/// buckets are marked deleted (a day's start), so the nodes purge them with the deleted ones.
async fn retire<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    let stmts = [
        Stmt::new(crate::schema_table("drive_pool"), vec![]),
        Stmt::new(
            "select slot, gen, sealed from drive_pool where day < ?",
            args![oldest_ready_day(now)],
        ),
    ];
    let rows = svc.db.execute_many(&stmts).await.map_err(db_err)?;
    let at = azlin_proto::time::day_start(now);
    let masters = svc.verifying_masters(now).await?;
    for s in slots_of(rows.get(1)) {
        let sql = "delete from drive_pool where slot = ?";
        let gone = svc
            .db
            .execute(sql, args![s.slot.clone()])
            .await
            .map_err(db_err)?;
        let key = key_of(&masters, s.gen);
        let opened = key.and_then(|k| open_slot(&k, &s.slot, &s.sealed).ok());
        let (1, Some((id, _))) = (gone, opened) else {
            continue; // taken meanwhile, or its master is gone: the drive stays unused
        };
        let sql =
            "update drives set status = 'retired', deleted_at = ? where id = ? and status = 'pool'";
        let retired = svc
            .db
            .execute(sql, args![at, id.clone()])
            .await
            .map_err(db_err)?;
        if retired == 1 {
            let rows = svc
                .db
                .query("select bucket from drives where id = ?", args![id])
                .await
                .map_err(db_err)?;
            if let Some(bucket) = rows.first().map(|r| r.str("bucket")) {
                drives::change_bucket(svc, &bucket, |b, _| b.deleted_at = Some(at)).await?;
            }
        }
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
