//! What the token server's guards may still count as foreign (ARCH29 9.12.2, 9.12.4, unit U3a): every `Service` of the suite is checked when it is dropped, so a statement that went
//! through the handle of one database and named a table of another fails the test that sent it unless it is one of [`SEAM`], the statements the next units remove (U3b: the bucket mirror and the
//! sweeps A1, A2 and A4; U3c: the four money flows). The list only goes down: a row whose statement is gone is deleted with the unit that removed it.

use super::*;
use azlin_proto::q::Db;

/// `(the handle the statement went through, the table of another database it named, why it is still there)`.
pub(crate) const SEAM: &[(Db, &str, &str)] = &[
    (
        Db::Ctl,
        "drives",
        "the drive's accounts rows beside the bucket row in one transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Ctl,
        "drive_tokens",
        "the drive's accounts rows beside the bucket row in one transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Ctl,
        "drive_members",
        "the hand-over makes the new owner a device again, beside the bucket row in one transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Ctl,
        "lockdown_log",
        "the drive's accounts rows beside the bucket row in one transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Ctl,
        "public_links",
        "the drive's accounts rows beside the bucket row in one transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Ctl,
        "drive_pool",
        "the drive's accounts rows beside the bucket row in one transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Ctl,
        "payment_events",
        "record_noted: the notes of the payment pages beside the events in one transaction (U3c)",
    ),
    (
        Db::Biz,
        "drive_pool",
        "the approval takes the pool's slot in the same transaction as the payment (the money flows, U3c)",
    ),
    (
        Db::Accounts,
        "buckets",
        "a ctl table in the drive's accounts transaction (the bucket mirror, U3b: A1, A2, A4 and the seam)",
    ),
    (
        Db::Accounts,
        "revocations",
        "a ctl table in the drive's accounts transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Accounts,
        "restore_requests",
        "a ctl table in the drive's accounts transaction (the lockdown and restore flows, U3b)",
    ),
    (
        Db::Accounts,
        "node_events",
        "a ctl table in the drive's accounts transaction (the lockdown start's event, U3b)",
    ),
    (
        Db::Accounts,
        "vouchers",
        "a biz table in the drive's accounts transaction (the voucher flows, U3c)",
    ),
    (
        Db::Accounts,
        "checkouts",
        "a biz table in the drive's accounts transaction (the money flows, U3c)",
    ),
    (
        Db::Biz,
        "drives",
        "the credit: the checkout's months and the drive's period in one transaction (the money flows, U3c)",
    ),
    (
        Db::Biz,
        "lockdown_log",
        "the credit: the checkout's months and the drive's period in one transaction (the money flows, U3c)",
    ),
    (
        Db::Accounts,
        "access_keys",
        "the ban's ctl steps (the keys, the link blocks, the received shares) in the drive's transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Accounts,
        "link_blocks",
        "the ban's ctl steps (the keys, the link blocks, the received shares) in the drive's transaction (the bucket mirror, U3b)",
    ),
    (
        Db::Accounts,
        "share_grants",
        "the ban's ctl steps (the keys, the link blocks, the received shares) in the drive's transaction (the bucket mirror, U3b)",
    ),
];

/// What the guards of `dbs` counted outside [`SEAM`], as sentences.
pub(crate) fn outside_the_seam<H: HttpPost>(dbs: &Stores<H>) -> Vec<String> {
    let mut found = Vec::new();
    for h in dbs.all() {
        for (table, home, n) in h.counts().tables {
            if !SEAM.iter().any(|(db, t, _)| *db == h.db() && *t == table) {
                found.push(format!(
                    "the {} handle sent {n} statement(s) that name {table}, a table of {}",
                    h.db().name(),
                    home.name()
                ));
            }
        }
    }
    found
}

impl<H: HttpPost> Drop for Service<H> {
    fn drop(&mut self) {
        // a test that already failed has said what it has to say
        if std::thread::panicking() {
            return;
        }
        let outside = outside_the_seam(&self.dbs);
        assert!(
            outside.is_empty(),
            "the token server sent statements through the wrong handle (ARCH29 9.12.2; the ones still allowed are SEAM): {outside:?}"
        );
    }
}

/// Every row of [`SEAM`] is a real foreign pair: its table lives in another database than its handle's (a row that names a table of its own handle would allow nothing).
#[test]
fn arch31_4p_every_seam_row_names_a_table_of_another_database() {
    for (db, table, why) in SEAM {
        assert!(
            azlin_proto::dbs::foreign_table(*db, &format!("select 1 from {table}")).is_some(),
            "{table} lives in the {} database: no statement of it is foreign there ({why})",
            db.name()
        );
    }
}

/// The check itself: a statement that goes through the wrong handle is counted, named outside the seam, and fails the test whose service is dropped.
#[test]
fn arch31_4p_a_statement_through_the_wrong_handle_fails_the_test_that_sent_it() {
    use super::sqlite_db::sqlite_service;
    let (svc, _db) = sqlite_service();
    // a plain read of a biz table that no flow of the seam reads through the accounts handle
    crate::tests::ready(
        svc.dbs
            .accounts
            .query("select count(*) from tax_journal", vec![]),
    )
    .expect("counted, not refused: the logical split has one physical database");
    let outside = outside_the_seam(&svc.dbs);
    assert_eq!(outside.len(), 1, "{outside:?}");
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(svc)));
    assert!(
        caught.is_err(),
        "dropping the service refuses what its guards counted"
    );
}
