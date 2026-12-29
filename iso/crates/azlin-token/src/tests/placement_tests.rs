//! Which block takes a new drive, and which nodes a client is sent to, on what the nodes
//! reported (REVIEW28 X-AR2-A1, X-AR2-C2): the reports are unsigned rows any node token can
//! write, so a report counts only while it is recent - judged on the control database's clock,
//! never a node's stamp against a Worker's - and a block nobody reports for takes no drive. A
//! child of `repeats_sqlite_tests`, whose readers it uses.

use super::*;
use crate::sqlite_db::sqlite_service;

const DB_NOW: &str = azlin_proto::control::DB_NOW_SQL;

/// Block `id` on the local backend.
fn block(db: &Sqlite, id: i64) {
    db.exec(&format!(
        "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values({id}, 'b{id}', 'http://127.0.0.1:{}', 'bk', 2, 1, 'local', 1)",
        9000 + id
    ));
    db.sign_rows();
}

/// Node `id`, the `slot`th of block `block`.
fn node(db: &Sqlite, id: i64, block: i64, slot: i64) {
    db.exec(&format!(
        "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, created_at) values({id}, {block}, {slot}, 'n{id}', 'sign{id}', 'box{id}', '10.0.0.{id}:7000', 'http://10.0.0.{id}:9000', '10.0.0.{id}', 100)"
    ));
    db.sign_rows();
}

/// Node `id`'s report, taken `age` seconds ago by the database's own clock (negative: ahead of
/// it): `used` of `total` bytes on its disks.
fn report(db: &Sqlite, id: i64, used: i64, total: i64, ready: bool, age: i64) {
    db.exec(&format!(
        "insert into node_status(node_id, ready, disk_used, disk_total, reported_at, received_at) values({id}, {}, {used}, {total}, {DB_NOW} - {age}, {DB_NOW} - {age})",
        i64::from(ready)
    ));
}

/// The block a new dev drive is placed on.
fn placed(svc: &Service<Sqlite>) -> Result<i64, u16> {
    ready(crate::drives::create_drive(svc, "100GB", false, 0, None, T))
        .map(|(drive, _)| drive.block_id)
        .map_err(|e| e.status)
}

/// REVIEW28 X-AR2-A1: a block that never reported has no fill to compare. It read as fill 0.0 -
/// the emptiest block - and the first drive of every new customer went to a block nobody had
/// heard from.
#[test]
fn x_ar2_a1_a_block_nobody_reports_for_is_not_chosen() {
    let (svc, db) = sqlite_service();
    block(&db, 1);
    block(&db, 2);
    node(&db, 1, 1, 0);
    node(&db, 2, 2, 0);
    report(&db, 1, 500, 1000, true, 5);
    assert_eq!(
        placed(&svc),
        Ok(1),
        "the block that reports, though half full"
    );
    // and when nobody reports, nobody is chosen
    let (svc, db) = sqlite_service();
    block(&db, 1);
    node(&db, 1, 1, 0);
    assert_eq!(
        placed(&svc),
        Err(503),
        "no block can take a drive right now"
    );
}

/// REVIEW28 X-AR2-A1: a node that went quiet no longer says how full its block is.
#[test]
fn x_ar2_a1_a_block_that_went_quiet_is_not_chosen() {
    let (svc, db) = sqlite_service();
    block(&db, 1);
    block(&db, 2);
    node(&db, 1, 1, 0);
    node(&db, 2, 2, 0);
    report(&db, 1, 500, 1000, true, 5);
    // a tenth full, an hour ago
    report(&db, 2, 100, 1000, true, 3600);
    assert_eq!(placed(&svc), Ok(1));
    // a stamp from the database's future is no sign of life either
    let (svc, db) = sqlite_service();
    block(&db, 1);
    block(&db, 2);
    node(&db, 1, 1, 0);
    node(&db, 2, 2, 0);
    report(&db, 1, 500, 1000, true, 5);
    report(&db, 2, 100, 1000, true, -3600);
    assert_eq!(placed(&svc), Ok(1));
}

/// REVIEW28 X-AR2-A1: a node's disk is taken within its total. One that reports a negative use
/// cancelled the use of the others and made its block the emptiest.
#[test]
fn x_ar2_a1_a_nodes_disk_is_taken_within_its_total() {
    let (svc, db) = sqlite_service();
    block(&db, 1);
    block(&db, 2);
    node(&db, 1, 1, 0);
    node(&db, 3, 1, 1);
    node(&db, 2, 2, 0);
    let tb = 1_000_000_000_000;
    // block 1: a lying node (-9 TB used of 1) and an honest one at 90 %
    report(&db, 1, -9 * tb, tb, true, 5);
    report(&db, 3, 9 * tb / 10, tb, true, 5);
    // block 2: 30 %
    report(&db, 2, 3 * tb / 10, tb, true, 5);
    assert_eq!(
        placed(&svc),
        Ok(2),
        "block 1 is 45 % full with the liar taken at zero use, block 2 30 %"
    );
}

/// REVIEW28 X-AR2-C2: a node that stopped reporting is not "ready" for ever, and gets no
/// address clients dial.
#[test]
fn x_ar2_c2_a_node_that_stopped_reporting_is_not_ready_and_gets_no_address() {
    let listed = |age: i64| {
        let (svc, db) = sqlite_service();
        block(&db, 1);
        node(&db, 1, 1, 0);
        report(&db, 1, 10, 1000, true, age);
        let (list, _) = ready(crate::drives::node_list(&svc, 1, false, T)).expect("the list");
        assert_eq!(list.len(), 1, "{list:?}");
        (
            list[0]["ready"].as_bool(),
            list[0]["iroh_addrs"].as_array().map_or(0, Vec::len),
        )
    };
    assert_eq!(listed(5), (Some(true), 1), "reported just now");
    assert_eq!(listed(3600), (Some(false), 0), "silent for an hour");
    assert_eq!(
        listed(-3600),
        (Some(false), 0),
        "stamped in the database's future"
    );
}
