//! A3, A5 and A9 of ARCH29 9.12.2 (unit U3a, 9.12.5 "differential test for every rewrite"): the drive read in its own database and the bucket's block and the
//! rollout's knob read in ONE request of two statements to the control database give what the one joined statement gave, in every case of the join; and the
//! request path pays one more request for it (4PD-10).

use super::sqlite_db::{seed_drive, sqlite_service, Sqlite};
use super::*;
use crate::tests::ready;

/// The statement the point reads replaced: the drive's row with the bucket's block and the knob's three columns, as `find_drive` selected them.
const OLD_JOIN: &str = "select b.block_id as bucket_block_id, (select value from node_config where key = ?1) as req_value, (select version from node_config where key = ?1) as req_version, (select sig from node_config where key = ?1) as req_sig from drives d left join buckets b on b.name = d.bucket where d.id = ?2";

type Knob = Option<(String, i64, Option<String>)>;

/// What the old join said: the block and the knob.
fn old_answer(svc: &Service<Sqlite>) -> (Option<i64>, Knob) {
    let rows = ready(svc.db.query(
        OLD_JOIN,
        args![azlin_proto::rowsig::DRIVE_MAC_REQUIRED_KEY, "d_x"],
    ))
    .expect("the old join runs on the one physical database");
    let r = rows.first().expect("the drive d_x is there");
    (
        r.opt_i64("bucket_block_id"),
        r.opt_str("req_value")
            .map(|v| (v, r.i64("req_version"), r.opt_str("req_sig"))),
    )
}

fn new_answer(svc: &Service<Sqlite>) -> (Option<i64>, Knob) {
    let facts = ready(drives::entitlement::ctl_facts(svc, "d-x")).expect("the two reads run");
    (facts.block_id, facts.knob)
}

/// Every case of the join: a bucket row with a block (the column is not null), no bucket row, and each of them with the knob's row (with and without a signature) and without it.
#[test]
fn arch31_4p_the_point_reads_equal_the_join_in_every_case() {
    let knob_rows: [Option<(&str, i64, Option<&str>)>; 3] =
        [None, Some(("1", 3, Some("ab"))), Some(("0", 4, None))];
    for bucket_case in ["with a block", "no bucket row"] {
        for knob in knob_rows {
            let (svc, db) = sqlite_service();
            seed_drive(&db, "active", 2_000_000_000, 1_700_000_000);
            if let Some((value, version, sig)) = knob {
                let sig = sig.map_or("null".to_string(), |s| format!("'{s}'"));
                db.exec(&format!(
                    "insert into node_config(key, value, version, sig) values('drive_mac_required', '{value}', {version}, {sig})"
                ));
            }
            match bucket_case {
                "no bucket row" => db.exec("delete from buckets where name = 'd-x'"),
                _ => {}
            }
            let (old, new) = (old_answer(&svc), new_answer(&svc));
            assert_eq!(new, old, "{bucket_case}, knob {knob:?}");
        }
    }
}

/// The price of it: `find_drive` is two requests now (the drive in its database, then both facts in one request to the control database), where it was one.
#[test]
fn arch31_4p_find_drive_costs_one_request_more_than_the_join_did() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", 2_000_000_000, 1_700_000_000);
    let before = db.requests();
    let found = ready(drives::find_drive(&svc, "d_x")).expect("the drive reads");
    assert!(found.is_some(), "the seeded drive is found");
    assert_eq!(
        db.requests() - before,
        2,
        "the drive's row, then the control database's two statements"
    );
}

/// A bucket the drive's row does not name by its own name is refused before the control database is asked at all (nothing is read for a row that opens nothing).
#[test]
fn arch31_4p_a_drive_that_names_another_bucket_is_refused_before_the_second_read() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", 2_000_000_000, 1_700_000_000);
    db.exec("update drives set bucket = 'd-other' where id = 'd_x'");
    let before = db.requests();
    let refused = ready(drives::find_drive(&svc, "d_x"));
    assert!(
        refused.is_err(),
        "the row names a bucket that is not its own"
    );
    assert_eq!(db.requests() - before, 1, "only the drive's row was read");
}
