//! The drive pool's slot (ARCH28 RF24, ARCH28-AR1-3; REVIEW28 X-AR1-8, X-AR1-9, X-AR1-17): a slot
//! is the single-use ticket of a pre-made drive, and it is taken by the transaction that uses the
//! drive - the claim is that transaction's first statement - so every way it can end (refused,
//! cut, its answer lost) leaves the pool and the handoffs adding up: ready slots plus drives named
//! by a handoff are the slots there were. Nothing is given back, because nothing is taken before.
//!
//! - `ar1_gate_the_pool_slot_is_claimed_in_a_transaction`: the token server's code deletes a slot
//!   in one place, inserts one in one, and has no `give_back` and no `take`.
//! - The approval's and the voucher's cut matrices are with their worlds
//!   (`provider_routes_tests.rs`, `cuts_tests.rs`); the retirement's is here.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

use azlin_proto::control::{Bucket, ReadOnlyWhy};
use azlin_proto::hrana::{Client, HttpPost, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::pins::gate::{Allow, Gate, Needle, Root};
use azlin_proto::rowsig;

use crate::cuts::every_cut;
use crate::price_tests::T0;
use crate::sqlite_db::{seed_drive, sqlite_service, Sqlite, TOKEN};
use crate::tests::ready;
use crate::{payments, pool, Service};

const FIRST_Y: &str = "dt_f_y.0.the-second-pool-drive-token";

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

fn today() -> i64 {
    T0.div_euclid(86_400)
}

/// `d_x`, a pool drive of 1TB made today, in slot `p_1`.
pub(crate) fn pool_x(db: &Sqlite) {
    seed_drive(db, "pool", pool::pool_period_until(today()), T0);
    db.exec("update drives set tier = '1TB' where id = 'd_x'");
    let sealed = pool::seal_slot(&pool::pool_key(&master()), "p_1", "d_x", TOKEN);
    db.exec(&format!(
        "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(1, 'p_1', '1TB', 0, '{sealed}', {})",
        today()
    ));
}

/// The rows of `d_y`, a second pool drive of 1TB made today (bucket `d-y`, block 1 as `d_x`'s),
/// without its slot: the test puts `p_2` in when it wants a refill to land.
fn drive_y(db: &Sqlite) {
    let bucket = Bucket {
        name: "d-y".into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::gib(1),
        read_only: false,
        canary: false,
        created_at: T0 - 86_400,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::Unpaid,
    };
    db.stmt(&rowsig::bucket_insert(&master(), &bucket));
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_y', 'd-y', 1, '1TB', {}, 'pool', {}, {})",
        1i64 << 30,
        pool::pool_period_until(today()),
        T0 - 86_400
    ));
}

/// The statement that puts `d_y` in slot `p_2`.
fn slot_y() -> String {
    let sealed = pool::seal_slot(&pool::pool_key(&master()), "p_2", "d_y", FIRST_Y);
    format!(
        "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(2, 'p_2', '1TB', 0, '{sealed}', {})",
        today()
    )
}

/// Checkout `ck_pool` of 1TB for 12 months, pending, with its app's claim key: the secret that
/// opens its sealed signup.
fn checkout(db: &Sqlite) -> [u8; 32] {
    let (secret, public) = azlin_proto::claim::generate();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, claim_key) values('ck_pool', '1TB', 'card', 12, 5999, 'DE', 190, 'pending', {}, 'EUR', '{}')",
        T0 - 86_400,
        crate::claim_key_tests::row("ck_pool", &public)
    ));
    secret
}

/// The drive the sealed signup of `ck_pool` hands to the app holding `secret`.
fn handed_out(db: &Sqlite, secret: &[u8; 32]) -> serde_json::Value {
    let sealed = db.column("select sealed from signup_handoff where checkout_id = 'ck_pool'");
    let sealed = sealed[0].clone().expect("a sealed signup");
    let plain = azlin_proto::claim::open(
        secret,
        "ck_pool",
        &crate::claim_key_tests::sealed("ck_pool", &sealed),
    )
    .expect("it opens");
    serde_json::from_slice(&plain).expect("the signup")
}

// ---- the gate --------------------------------------------------------------------------------

/// ARCH28 RF24's gate (B-18): the token server's code takes a slot with ONE statement
/// (`pool::DELETE_SLOT`, in `Picked::claim` and in the retirement, both as a `cas` of a
/// transaction), puts a slot in at ONE place (`provision`: the pool is filled in one place), and
/// has no `give_back` - the compensation that could never be made complete - and no `take`, the
/// pick that deleted the slot before the transaction that used it.
#[test]
fn ar1_gate_the_pool_slot_is_claimed_in_a_transaction() {
    Gate {
        name: "ar1_gate_the_pool_slot_is_claimed_in_a_transaction",
        roots: &[Root {
            dir: "iso/crates/azlin-token",
            min_files: 20,
        }],
        needles: vec![
            Needle::text(
                "give_back",
                &["pool::give_back(svc, &drive, &token, now).await;"],
                &["pool::pick(svc, &tier, now).await?;"],
            ),
            Needle::text(
                "pool::take(",
                &["let (drive, token) = pool::take(svc, &tier, now).await?;"],
                &["let picked = pool::pick(svc, &tier, now).await?;"],
            ),
            Needle::text(
                "delete from drive_pool",
                &["svc.db.execute(\"delete from drive_pool where slot = ?\", a).await?;"],
                &["svc.db.query(\"select slot from drive_pool where day < ?\", a).await?;"],
            ),
            Needle::text(
                "into drive_pool",
                &["Stmt::new(\"insert into drive_pool(rowid, slot) values(?,?)\", a);"],
                &["Stmt::new(\"select 1 from drive_pool\", a);"],
            ),
        ],
        allows: &[
            Allow::exactly(
                "iso/crates/azlin-token/src/pool.rs",
                "delete from drive_pool",
                1,
                "DELETE_SLOT: the one statement that takes a slot (Picked::claim, retire)",
            ),
            Allow::exactly(
                "iso/crates/azlin-token/src/pool.rs",
                "into drive_pool",
                1,
                "provision: the pool is filled in one place",
            ),
        ],
    }
    .run();
}

// ---- a pick writes nothing; a claim takes one slot once ---------------------------------------

/// X-AR1-9: a slot is taken by the transaction that claims it, once. The pick took nothing; a
/// slot another approval took between the pick and the commit refuses the commit whole
/// (`SLOT_TAKEN`) and nothing else of it is written; and the same pick claimed again - a replayed
/// transaction - is refused too, so one slot never gives two customers a drive. Before, the slot
/// was deleted by the pick, in a request of its own.
#[test]
fn x_ar1_9_a_slot_is_taken_by_its_claim_once_and_a_taken_slot_refuses_the_commit() {
    let (svc, db) = sqlite_service();
    pool_x(&db);
    let picked = ready(pool::pick(&svc, "1TB", T0)).expect("a drive of the pool");
    assert_eq!(picked.drive.id, "d_x");
    assert_eq!(db.count("from drive_pool"), 1, "a pick takes nothing");
    let handoff = || {
        Stmt::new(
            "insert into signup_handoff(checkout_id, sealed, day) values('ck_pool', 'sealed', 1)",
            vec![],
        )
    };
    // another approval takes the slot between this pick and its commit
    db.exec("delete from drive_pool where slot = 'p_1'");
    let mut tx = Tx::new();
    picked.claim(&mut tx);
    tx.push(handoff());
    let refused = ready(svc.db.commit(&tx));
    assert!(
        matches!(refused, Err(TxError::Refused(ref why)) if why == pool::SLOT_TAKEN),
        "{refused:?}"
    );
    assert_eq!(
        db.count("from signup_handoff"),
        0,
        "nothing else of the transaction was written"
    );
    // the control: a slot that is there is taken by the claim, with the rest of the transaction
    pool_x_slot_again(&db);
    let picked = ready(pool::pick(&svc, "1TB", T0)).expect("the slot is back");
    let mut tx = Tx::new();
    picked.claim(&mut tx);
    tx.push(handoff());
    ready(svc.db.commit(&tx)).expect("the claim commits");
    assert_eq!(db.count("from drive_pool"), 0, "the slot is taken");
    assert_eq!(db.count("from signup_handoff"), 1, "with the handoff");
    // the same pick claimed again: the slot is gone
    let mut again = Tx::new();
    picked.claim(&mut again);
    let replayed = ready(svc.db.commit(&again));
    assert!(
        matches!(replayed, Err(TxError::Refused(ref why)) if why == pool::SLOT_TAKEN),
        "{replayed:?}"
    );
}

/// `p_1` for `d_x` again (the test took it away to play the other approval).
fn pool_x_slot_again(db: &Sqlite) {
    let sealed = pool::seal_slot(&pool::pool_key(&master()), "p_1", "d_x", TOKEN);
    db.exec(&format!(
        "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(1, 'p_1', '1TB', 0, '{sealed}', {})",
        today()
    ));
}

/// X-AR1-9: the approval's transaction takes the slot as its FIRST statement - right after
/// `BEGIN IMMEDIATE` - and once. Before, the slot was deleted by a request of its own, ahead of the
/// transaction, and a failure or a cut between the two left a drive taken and nowhere.
#[test]
fn x_ar1_9_the_slot_is_taken_by_the_first_statement_of_the_approval_s_transaction() {
    let (svc, db) = sqlite_service();
    pool_x(&db);
    let secret = checkout(&db);
    ready(payments::approve(&svc, "ck_pool", T0)).expect("approved");
    assert_eq!(handed_out(&db, &secret)["drive"]["id"], "d_x");
    let sent = db.sent.lock().unwrap().clone();
    let takes: Vec<usize> = sent
        .iter()
        .enumerate()
        .filter(|(_, s)| s.starts_with("delete from drive_pool"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(takes.len(), 1, "one slot taken: {sent:#?}");
    let at = takes[0];
    assert!(at > 0, "{sent:#?}");
    assert_eq!(
        sent[at - 1],
        azlin_proto::hrana::BEGIN,
        "the first statement of its transaction: {sent:#?}"
    );
    let handoff = sent
        .iter()
        .position(|s| s.starts_with("insert into signup_handoff"))
        .expect("the handoff is written");
    assert!(at < handoff, "the slot before the handoff: {sent:#?}");
}

/// X-AR1-9: an approval whose slot was taken between its pick and its commit picks another drive
/// and hands that out, once. Between the two requests another approval takes `p_1` (the only
/// slot) and a refill puts `p_2` in: the claim of `p_1` refuses the commit with nothing written,
/// and the next pick is `d_y`. Before, the pick had deleted `p_1` already and the commit went in
/// with `d_x`, while `p_2` was left to a second customer's pick.
#[test]
fn x_ar1_9_an_approval_whose_slot_was_taken_meanwhile_hands_out_another_drive() {
    let (svc, db) = sqlite_service();
    pool_x(&db);
    drive_y(&db);
    let secret = checkout(&db);
    db.interleave(
        "insert into signup_handoff",
        &format!("delete from drive_pool where slot = 'p_1'; {}", slot_y()),
    );
    ready(payments::approve(&svc, "ck_pool", T0)).expect("approved");
    db.assert_spent();
    assert_eq!(db.count("from signup_handoff"), 1, "one drive handed out");
    assert_eq!(
        handed_out(&db, &secret)["drive"]["id"],
        "d_y",
        "the drive of the slot that was still there"
    );
    assert_eq!(
        db.count("from drive_pool"),
        0,
        "no slot left, none given back"
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_pool' and kind = 'paid'"),
        1,
        "one sale"
    );
}

// ---- the retirement is one transaction (X-AR1-8) ------------------------------------------------

/// `d_x` as a pool drive made `POOL_MAX_AGE_DAYS + 1` days ago, in slot `p_old`: past its age, so
/// the tick retires it. `gen` is the generation of the master that sealed the slot.
fn aged_pool_x(db: &Sqlite, gen: u32) {
    let day = today() - pool::POOL_MAX_AGE_DAYS.to_i64() - 1;
    seed_drive(db, "pool", pool::pool_period_until(day), T0);
    let sealed = pool::seal_slot(&pool::pool_key(&master()), "p_old", "d_x", TOKEN);
    db.exec(&format!(
        "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(1, 'p_old', '100GB', {gen}, '{sealed}', {day})"
    ));
}

/// A retirement is whole or not at all: the slot there, the drive a pool drive and the bucket not
/// marked - or the slot gone, the drive retired and the bucket marked deleted.
fn retirement_holds(db: &Sqlite) -> Result<(), String> {
    let slot = db.count("from drive_pool where slot = 'p_old'");
    let retired =
        db.count("from drives where id = 'd_x' and status = 'retired' and deleted_at is not null");
    let marked = db.count("from buckets where name = 'd-x' and deleted_at is not null");
    match (slot, retired, marked) {
        (1, 0, 0) | (0, 1, 1) => Ok(()),
        (slot, retired, marked) => Err(format!(
            "a retirement is half done: slot {slot}, drive retired {retired}, bucket marked {marked}"
        )),
    }
}

/// X-AR1-8: the slot, the drive and the bucket of an aged pool drive are retired in ONE
/// transaction, so a cut at any request strands neither a pool drive that is counted as sold nor
/// a bucket that is never purged; the next tick finishes what a cut stopped. Before, the slot was
/// deleted, then the drive updated, then the bucket marked, three requests, and a failure after
/// the first left a drive nobody could retire any more (its slot was the only pointer to it).
#[test]
fn x_ar1_8_a_retirement_is_one_transaction_and_survives_a_cut_at_every_request() {
    let tick = |_: &Sqlite, svc: &Service<Sqlite>| -> Result<(), String> {
        ready(pool::ensure_pools(svc, T0));
        Ok(())
    };
    let ran = every_cut(
        "pool_retire",
        || {
            let (svc, db) = sqlite_service();
            aged_pool_x(&db, 0);
            (db, svc)
        },
        tick,
        tick,
        |db, _| retirement_holds(db),
        |db, _| {
            format!(
                "slot {} retired {} marked {}",
                db.count("from drive_pool where slot = 'p_old'"),
                db.count("from drives where id = 'd_x' and status = 'retired'"),
                db.count("from buckets where name = 'd-x' and deleted_at is not null")
            )
        },
    );
    assert!(ran.requests >= 4, "{ran:?}");
}

/// X-AR1-8: a slot this server cannot open (sealed by a generation it does not hold) is left as it
/// is - it is the only pointer to its drive, and a server that holds the master retires it. Before,
/// the slot was deleted first and the drive left unused for ever.
#[test]
fn x_ar1_8_an_aged_slot_this_server_cannot_open_is_left_as_it_is() {
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 5);
    ready(pool::ensure_pools(&svc, T0));
    assert_eq!(
        db.count("from drive_pool where slot = 'p_old'"),
        1,
        "the slot stays"
    );
    assert_eq!(
        db.count("from drives where id = 'd_x' and status = 'pool'"),
        1,
        "its drive is not retired on a guess"
    );
    assert_eq!(
        db.count("from buckets where name = 'd-x' and deleted_at is not null"),
        0
    );
}

/// X-AR1-8: the slot of a drive that is no pool drive any more (it was handed out) is deleted
/// alone, and the drive and its bucket are left as they are. A retirement must never retire a drive
/// somebody holds.
#[test]
fn x_ar1_8_the_aged_slot_of_a_drive_that_was_handed_out_loses_only_its_slot() {
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 0);
    db.exec("update drives set status = 'active' where id = 'd_x'");
    ready(pool::ensure_pools(&svc, T0));
    assert_eq!(db.count("from drive_pool where slot = 'p_old'"), 0);
    assert_eq!(
        db.count("from drives where id = 'd_x' and status = 'active'"),
        1,
        "the drive somebody holds is untouched"
    );
    assert_eq!(
        db.count("from buckets where name = 'd-x' and deleted_at is not null"),
        0
    );
}

/// X-AR1-8: an approval takes the aged slot between the retirement's read and its commit: the
/// retirement's claim refuses the whole, and the drive the approval is handing out is not retired.
#[test]
fn x_ar1_8_an_aged_slot_taken_meanwhile_retires_nothing() {
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 0);
    db.interleave(
        "update drives set tier = ?",
        "delete from drive_pool where slot = 'p_old'",
    );
    ready(pool::ensure_pools(&svc, T0));
    db.assert_spent();
    assert_eq!(
        db.count("from drives where id = 'd_x' and status = 'pool'"),
        1,
        "the drive is still a pool drive"
    );
    assert_eq!(
        db.count("from buckets where name = 'd-x' and deleted_at is not null"),
        0
    );
}

/// WO-1: a retired pool drive is a signed row (status `retired`, the version one more) with its
/// deletion mark; the retirement of a drive whose record does not verify retires nothing - its slot,
/// its drive and its bucket stay as they are, for the tick's sweep of the drives' records to page.
#[test]
fn wo_1_a_retired_pool_drive_is_a_signed_row_and_a_forged_one_is_left() {
    use crate::drives::entitlement_tests::{row_of, trust};
    use crate::sqlite_db::{seeded, signed_drive_sql};
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 0);
    ready(pool::ensure_pools(&svc, T0));
    retirement_holds(&db).expect("whole");
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("retired", 1, rowsig::DriveTrust::Signed)
    );
    // a pool drive MAC'd by the server whose tier a writer raised
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 0);
    let day = today() - pool::POOL_MAX_AGE_DAYS.to_i64() - 1;
    db.exec(&signed_drive_sql(
        &seeded("pool", pool::pool_period_until(day)),
        1,
    ));
    db.exec("update drives set tier = '10TB' where id = 'd_x'");
    ready(pool::ensure_pools(&svc, T0));
    assert_eq!(
        db.count("from drive_pool where slot = 'p_old'"),
        1,
        "the slot stays"
    );
    assert_eq!(
        db.count("from drives where id = 'd_x' and status = 'pool' and deleted_at is null"),
        1,
        "the drive is left as the writer left it"
    );
    assert_eq!(
        db.count("from buckets where name = 'd-x' and deleted_at is not null"),
        0
    );
}

/// WO-1: a pool drive handed out between the retirement's read and its commit moved the drive's
/// version: the retirement reads it again, finds no pool drive, and deletes only the slot nobody
/// can use (the drive stays, signed as the hand-out left it).
#[test]
fn wo_1_a_pool_drive_handed_out_meanwhile_loses_only_its_slot() {
    use crate::drives::entitlement_tests::{row_of, trust};
    use crate::sqlite_db::{seeded, signed_drive_sql};
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 0);
    let day = today() - pool::POOL_MAX_AGE_DAYS.to_i64() - 1;
    let period = pool::pool_period_until(day);
    db.exec(&signed_drive_sql(&seeded("pool", period), 1));
    // its first refresh: active, a signed write at the next version
    db.interleave(
        "update drives set tier = ?",
        &signed_drive_sql(&seeded("active", period), 2),
    );
    ready(pool::ensure_pools(&svc, T0));
    db.assert_spent();
    assert_eq!(db.count("from drive_pool where slot = 'p_old'"), 0);
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("active", 2, rowsig::DriveTrust::Signed),
        "the drive somebody holds is untouched"
    );
    assert_eq!(
        db.count("from buckets where name = 'd-x' and deleted_at is not null"),
        0
    );
}

// ---- aged slots this server cannot open do not hide the ones behind them (MONEY-APPS-3) ------------

/// `n` aged slots no master of this server holds (generation 5, a sealed text that opens nothing),
/// named `p_a00`... so they sort before `p_old`, made on `day`.
fn stuck_slots(db: &Sqlite, n: usize, day: i64) {
    for i in 0..n {
        db.exec(&format!(
            "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values({}, 'p_a{i:02}', '100GB', 5, 'a sealed text no master here opens', {day})",
            100 + i
        ));
    }
}

/// MONEY-APPS-3: the retirement read the 20 oldest aged slots at every tick and left the ones it
/// cannot open where they are (X-AR1-8, right), so 20 or more of them - the slots a retired token
/// master sealed - filled the batch for ever: no openable aged slot behind them was visited, its
/// drive stayed `pool` and its bucket was never marked deleted, while every tick logged the same
/// line. The pages walk past the last slot seen: the 21 that stay are read, and the openable one
/// behind them is retired.
#[test]
fn x_delta_money_apps_3_aged_slots_this_server_cannot_open_do_not_hide_the_ones_behind_them() {
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 0);
    stuck_slots(&db, 21, today() - pool::POOL_MAX_AGE_DAYS.to_i64() - 3);
    ready(pool::ensure_pools(&svc, T0));
    assert_eq!(
        db.count("from drive_pool where slot = 'p_old'"),
        0,
        "the slot behind the 21 that stay is retired"
    );
    assert_eq!(
        db.count("from drives where id = 'd_x' and status = 'retired' and deleted_at is not null"),
        1
    );
    assert_eq!(
        db.count("from buckets where name = 'd-x' and deleted_at is not null"),
        1
    );
    assert_eq!(
        db.count("from drive_pool where slot like 'p_a%'"),
        21,
        "the slots this server cannot open stay as they are"
    );
    // and the next tick finds nothing it can retire: the same rows, no write
    let changes = db.changes();
    ready(pool::ensure_pools(&svc, T0 + 5));
    assert_eq!(db.changes(), changes, "nothing more was written");
}

/// MONEY-APPS-3, slots of one day: the page boundary falls inside a day, so the cursor is the pair
/// (day, slot), not the day. 25 slots that stay, made the same day as the openable one and sorting
/// before it, with a row id that puts it last in a scan.
#[test]
fn x_delta_money_apps_3_the_pages_walk_through_the_slots_of_one_day() {
    let (svc, db) = sqlite_service();
    aged_pool_x(&db, 0);
    stuck_slots(&db, 25, today() - pool::POOL_MAX_AGE_DAYS.to_i64() - 1);
    db.exec("update drive_pool set rowid = 1000 where slot = 'p_old'");
    ready(pool::ensure_pools(&svc, T0));
    assert_eq!(db.count("from drive_pool where slot = 'p_old'"), 0);
    assert_eq!(
        db.count("from drives where id = 'd_x' and status = 'retired'"),
        1
    );
    assert_eq!(db.count("from drive_pool where slot like 'p_a%'"), 25);
}

// ---- one refill at a time, whatever becomes of it (X-AR1-17) --------------------------------

/// A database that never answers.
struct Hangs;

impl HttpPost for Hangs {
    fn post_json<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a str>,
        _: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(std::future::pending())
    }
}

/// X-AR1-17: a refill that is dropped while it waits for the database (the host's timeout, a
/// Worker invocation cut) lets the next tick refill. The flag that says "a refill runs" was set
/// and cleared by hand around the awaits, so a refill that never got to the end left it set for
/// ever and the pools of that server were never refilled again; now the guard clears it when it is
/// dropped, whatever the way.
#[test]
fn x_ar1_17_a_refill_dropped_mid_await_lets_the_next_tick_refill() {
    let cfg = crate::tests::service(false).config();
    let svc = Service::new(Client::new(Hangs, "http://127.0.0.1:1", None), cfg);
    let mut refill = Box::pin(pool::ensure_pools(&svc, T0));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        matches!(refill.as_mut().poll(&mut cx), Poll::Pending),
        "setup: the refill waits for the database"
    );
    let running = || {
        svc.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pool_refilling
    };
    assert!(running(), "the refill is running");
    // a second tick meanwhile does not start another (it would hang on this database)
    ready(pool::ensure_pools(&svc, T0 + 5));
    assert!(running(), "and the other one's turn did not clear it");
    drop(refill);
    assert!(
        !running(),
        "the refill ended with its future: the next tick refills"
    );
}
