//! The periodic work of a payments program, on a real SQLite with the schema files.

use super::*;
use crate::asks::T;
use crate::retention;
use crate::sqlite_db::sqlite_service;
use crate::tests::ready;

fn now() -> UnixSecs<WorkerClock> {
    UnixSecs::new(T)
}

#[test]
fn an_order_that_nobody_paid_is_forgotten_after_its_time() {
    let (svc, db) = sqlite_service();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at) values('ck_old', '1TB', 'card', 1, 499, 'pending', {}), ('ck_new', '1TB', 'card', 1, 499, 'pending', {})",
        T - kept::UNPAID_CHECKOUTS_SECS.to_i64() - 1,
        T - 60,
    ));
    assert!(matches!(ready(svc.tick_money(now())), Turn::Ran { .. }));
    assert_eq!(
        db.column("select id from checkouts"),
        [Some("ck_new".to_string())]
    );
}

/// Two programs run at the same minute, as when a slow one is not over yet. Else a mail of the books goes out twice.
#[test]
fn two_payments_programs_take_turns() {
    let (svc, _db) = sqlite_service();
    let lease = ready(azlin_proto::lease::take(
        &svc.dbs.accounts,
        LEASE,
        "the other one",
        LEASE_SECS,
    ));
    let Ok(azlin_proto::lease::Taken::Ours(lease)) = lease else {
        panic!("nobody has it yet");
    };
    assert_eq!(ready(svc.tick_money(now())), Turn::AnotherRuns);
    ready(lease.release(&svc.dbs.accounts)).unwrap();
    assert!(matches!(ready(svc.tick_money(now())), Turn::Ran { .. }));
    assert!(
        matches!(ready(svc.tick_money(now())), Turn::Ran { .. }),
        "the turn was given back"
    );
}

#[test]
fn a_turn_that_cannot_be_read_is_no_turn() {
    let (svc, db) = sqlite_service();
    db.fail_once("leases");
    assert_eq!(ready(svc.tick_money(now())), Turn::NotKnown);
}

#[test]
fn the_turn_of_the_whole_server_forgets_the_same_orders() {
    let all = retention(T);
    let words = |list: &[Stmt]| list.iter().map(|s| s.sql.to_string()).collect::<Vec<_>>();
    let (all, money) = (words(&all), words(&kept_money(now())));
    assert!(all.windows(money.len()).any(|part| part == money));
}
