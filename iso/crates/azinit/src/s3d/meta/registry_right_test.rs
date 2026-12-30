//! The right of somebody is looked up again in the step in which his change applies.

use azlin_regbase::{DeviceId, LogIndex, MemberId, MetaGroupId};
use azlin_registry::rows::DeviceState;
use azlin_registry::testkit::Fixture;
use azlin_registry::{ApplyCtx, Change, RegistryStore};

use super::super::bed_tests::{opened_by, put, take_out, Opened, DEVICE, NOW, TEN_MINUTES};
use super::*;

const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);
/// Her other device, which takes the first one out.
const PHONE: DeviceId = DeviceId::from_bytes([8; 16]);
const LEADER: u64 = 1;

/// A server that has the rows of `anna`, who has a second device.
fn server(anna: &Opened) -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    let who = &anna.owner.who;
    let base = Fixture::new();
    let phone = base.device_row(who.account, who.member, PHONE, DeviceState::Active);
    let mut rows = SqlRegistry::new(&db.conn);
    rows.commit(&anna.rows).unwrap();
    rows.commit(&[Change::PutDevice(phone)]).unwrap();
    db
}

/// One entry of the log, as the state machine applies it.
fn applies(db: &MetaDb, index: u64, request: &RaftRequest) -> Result<RaftResponse, MetaError> {
    let tx = db.conn.unchecked_transaction()?;
    let answer = MetaDb::apply_logged(&tx, index, Some(LEADER), request, &db.checker)?;
    tx.commit()?;
    Ok(answer)
}

fn is_there(db: &MetaDb, key: &str) -> bool {
    db.object("b", key, false).unwrap().is_some()
}

/// Anna takes her stolen laptop out, and in the same second the laptop writes a file over another server, which has not
/// heard of it yet. RED when only that server looks her right up: then the file counts in both orders.
#[test]
fn a_change_of_a_removed_device_is_refused_in_both_orders_of_the_two_entries() {
    let anna = opened_by(ANNA);
    let writes = anna.writes("photo", NOW + 2);
    let removes = |db: &MetaDb, index| {
        let at = LeaderTime::from_secs(NOW + 1);
        let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(index), at);
        take_out(&db.conn, &ctx, anna.owner.who.account, DEVICE, PHONE);
    };

    let first = server(&anna);
    removes(&first, 1);
    let said = applies(&first, 2, &writes).unwrap();
    assert_eq!(said, RaftResponse::RightGone);
    assert!(!is_there(&first, "photo"));

    let second = server(&anna);
    let said = applies(&second, 1, &writes).unwrap();
    assert!(is_there(&second, "photo"), "{said:?}");
    removes(&second, 2);
    assert!(is_there(&second, "photo"));
}

/// A right that was given until ten past. A leader whose clock is slow writes an entry after that, with a time before it. RED
/// when the time in the entry alone counts: the group has heard a later one, so a leader could give a right back by its
/// clock.
#[test]
fn a_right_that_ended_does_not_come_back_with_a_slow_clock() {
    let anna = opened_by(ANNA);
    let db = server(&anna);
    let in_time = applies(&db, 1, &anna.writes("in time", NOW + TEN_MINUTES - 1)).unwrap();
    assert!(is_there(&db, "in time"), "{in_time:?}");

    // somebody else's change, from which the group knows how late it is
    applies(&db, 2, &put("later", NOW + TEN_MINUTES + 1)).unwrap();
    let said = applies(&db, 3, &anna.writes("too late", NOW + 1)).unwrap();
    assert_eq!(said, RaftResponse::RightGone);
    assert!(!is_there(&db, "too late"));
}

/// RED when a right that nobody could look up counts as "he may", and also when it counts as "he may not": the server
/// whose disk fails would go on with other rows than the rest of the group.
#[test]
fn a_right_that_cannot_be_looked_up_is_neither_yes_nor_no() {
    let anna = opened_by(ANNA);
    let db = server(&anna);
    let tried = |db: &MetaDb, by: &[u8]| {
        let tx = db.conn.unchecked_transaction().unwrap();
        apply(&tx, 1, by, &put("photo", NOW), &db.checker)
    };
    let RaftRequest::Asked { by, .. } = anna.writes("photo", NOW) else {
        panic!("somebody asks for it");
    };
    let (_, cut) = by.split_last().unwrap();
    let said = tried(&db, cut);
    assert!(matches!(said, Err(MetaError::Encoding(_))), "{said:?}");

    let whole = tried(&db, &by);
    assert!(!matches!(whole, Ok(RaftResponse::RightGone) | Err(_)));
    db.conn.execute_batch("drop table reg_device").unwrap();
    let said = tried(&db, &by);
    assert!(said.is_err(), "{said:?}");
}
