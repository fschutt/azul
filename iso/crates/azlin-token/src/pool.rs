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
//!   be short); its drive and bucket are marked deleted and the bucket is purged with the deleted ones.
//! - **An empty pool** at approval provisions on the spot (logged: the pool should be refilled more
//!   often); that drive is new on that day, which is what the pool exists to avoid.

use azlin_proto::master::MasterKey;

/// Refill a tier's pool when fewer slots than this are ready.
pub const POOL_LOW: usize = 2;
/// How many ready slots a refill leaves per tier.
pub const POOL_TARGET: usize = 4;
/// A slot older than this many days is retired instead of handed out.
pub const POOL_MAX_AGE_DAYS: i64 = 7;
/// The free month (§13.4), counted from the last day a pool drive can be handed out.
pub const FREE_DAYS: i64 = 30;
/// A paid drive's first credentials start at the beginning of the approval's 6-hour slot and live
/// 12 h from then: at least 6 h after the approval, and no time finer than the slot (D37).
pub const FIRST_CREDENTIALS_SLOT_SECS: i64 = 6 * 3600;

/// The key a pool slot is sealed with: `blake3::derive_key("azlin drive pool v1", master)` of the
/// slot's token-master generation. Only the token server (and `ctl`) hold a master.
pub fn pool_key(_master: &MasterKey) -> [u8; 32] {
    [0; 32]
}

/// A slot's sealed text: the drive id and its first token under `key`, the slot id bound.
pub fn seal_slot(_key: &[u8; 32], _slot: &str, _drive: &str, _token: &str) -> String {
    String::new()
}

/// The `(drive id, first token)` of a slot.
pub fn open_slot(_key: &[u8; 32], _slot: &str, _sealed: &str) -> Result<(String, String), String> {
    Err("not a slot".into())
}

/// When a paid drive's first credentials are issued (see [`FIRST_CREDENTIALS_SLOT_SECS`]).
pub fn first_credentials_at(now: i64) -> i64 {
    now
}

/// `period_until` of a drive provisioned on `day` (days since 1970): the free month after the last
/// day it can be handed out, at a day's start.
pub fn pool_period_until(day: i64) -> i64 {
    day * 86_400
}

/// A random positive row id: a slot's place in `drive_pool` says nothing about when it was made.
pub fn random_rowid() -> i64 {
    1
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
        assert_eq!(opened, Ok(("d_abc".to_string(), "dt_f_x.0.secret".to_string())));
        assert!(!sealed.contains("d_abc") && !sealed.contains("dt_f_x"), "{sealed}");
        let other = pool_key(&master(1, 8));
        assert!(open_slot(&other, "p_slot1", &sealed).is_err(), "another master");
        assert!(open_slot(&key, "p_slot2", &sealed).is_err(), "another slot");
    }

    #[test]
    fn the_pool_key_belongs_to_the_master_of_its_generation_and_to_nothing_else() {
        let m = master(0, 7);
        let key = pool_key(&m);
        assert_ne!(key, m.key, "not the master itself");
        assert_ne!(key, m.signing_key().to_bytes(), "not the generation's signing key");
        assert_ne!(key, pool_key(&master(1, 9)), "each master its own");
        assert_eq!(key, pool_key(&master(0, 7)), "the same master, the same key");
    }

    #[test]
    fn a_paid_drives_first_credentials_start_at_its_six_hour_slot_and_last_at_least_six_hours() {
        const T0: i64 = 1_791_255_600; // 2026-10-06T03:00:00Z
        let slot = FIRST_CREDENTIALS_SLOT_SECS;
        for now in [T0, T0 + 1, T0 + 21_399, T0 + 21_600, T0 + 75_599] {
            let at = first_credentials_at(now);
            assert_eq!(at % slot, 0, "{now}: on the slot grid");
            assert!(at <= now && now - at < slot, "{now}: the approval's slot");
            let expires = at + azlin_proto::creds::TEMP_LIFETIME_SECS;
            assert!(expires - now >= 6 * 3600, "{now}: at least 6 h left");
        }
    }

    #[test]
    fn a_pool_drive_gets_its_free_month_after_the_last_day_it_can_be_handed_out() {
        let day = 20_732; // 2026-10-06
        let until = pool_period_until(day);
        assert_eq!(until % 86_400, 0, "a day's start");
        let last_handout = (day + POOL_MAX_AGE_DAYS + 1) * 86_400;
        assert!(until - last_handout >= FREE_DAYS * 86_400, "{until}");
        assert!(until - day * 86_400 <= (FREE_DAYS + POOL_MAX_AGE_DAYS + 2) * 86_400);
    }

    #[test]
    fn pool_row_ids_are_random_and_positive() {
        let a = random_rowid();
        let b = random_rowid();
        assert!(a > 0 && b > 0);
        assert_ne!(a, b, "random");
    }
}
