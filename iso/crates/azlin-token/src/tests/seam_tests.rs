//! What the token server's guards may still count as foreign: every `Service` of the suite is checked when it is dropped, so a statement
//! that went through the handle of one database and named a table of another fails the test that sent it, unless it is one of [`SEAM`].
//! The list only goes down: a row whose statement is gone is deleted with it.

use super::*;
use azlin_proto::q::Db;

/// `(the handle the statement went through, the table of another database it named, why it is still there)`.
pub(crate) const SEAM: &[(Db, &str, &str)] = &[
    (
        Db::Accounts,
        "checkouts",
        "a checkout that is given up is written together with the kept answer, which stands in accounts",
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
