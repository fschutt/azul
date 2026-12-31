//! A database behind the code, as azctl's commands meet it (REVIEW28 X-AR3-N6, the schema-gap
//! sweep): a read of a table or a column the database lacks was sorted by SQLite's English
//! (`contains("no such table")`) and taken for "no rows" - an empty journal, no generation, no
//! pool, nothing signed - so a guard turned itself off or a number was decided from nothing, with
//! no word to the operator. Now the command refuses ([`super::hint`]: `not_configured`, the
//! engine's words, `azctl schema apply`).
//!
//! Each test enters through the function the command calls (the generations a guard reads, the
//! archive list, the signed book, the capacity plan, the annual return, `finance journal`,
//! `finance post`) over a stand-in whose schema is applied and then loses one table or column; the
//! control is the same call on the whole database, and the schema applied BETWEEN two reads is no
//! memory of "none": the same call reads again. Two arms stay lenient on purpose and say so (class
//! B: the restore's fresh-database count, the schema gate's own look); their tests pin that.

use std::future::Future;

use super::tests::{with_db, with_db_vars};
use super::{found, Found, SCHEMA_SQL};
use crate::ctl::control::Ctl;
use crate::ctl::out;

/// A trial database whose schema is applied (control.sql and tax.sql), `f` run on it.
fn whole<F, Fut>(f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        f(ctl).await;
    });
}

/// `sql` run on the database.
async fn run(ctl: &Ctl, sql: &str) {
    ctl.client
        .execute(sql, vec![])
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// The error of a call that must refuse.
fn refused<T>(r: anyhow::Result<T>, why: &str) -> anyhow::Error {
    match r {
        Ok(_) => panic!("{why}"),
        Err(e) => e,
    }
}

/// `e` is the schema gap's refusal: `not_configured`, the engine's words naming `what` (the table
/// or the column), and the way out.
fn assert_gap(e: &anyhow::Error, what: &str) {
    let said = format!("{e:#}");
    assert_eq!(out::kind_of(e), out::NOT_CONFIGURED, "{said}");
    assert!(
        said.contains(what),
        "the engine's words name {what}: {said}"
    );
    assert!(said.contains("azctl schema apply"), "the way out: {said}");
}

// ---- control.rs: the generations every signature guard reads ---------------------------------------------

/// `Ctl::generations` read a missing `master_generations` as "no generation yet": the database of
/// before generations. Its callers read an empty list as "every row counts". Now the read refuses;
/// a whole database with no generation yet is still empty, and the table applied again reads again.
#[test]
fn x_ar3_n6_generations_of_a_database_without_their_table_refuse_and_are_never_empty() {
    whole(|ctl| async move {
        let none = ctl.generations().await.expect("setup: a whole database");
        assert!(none.is_empty(), "setup: no generation published yet");
        run(&ctl, "drop table master_generations").await;
        let e = refused(
            ctl.generations().await,
            "the table is gone: the old code read it as no generation",
        );
        assert_gap(&e, "master_generations");
        ctl.apply_schema().await.unwrap();
        let again = ctl.generations().await.expect("the table is back");
        assert!(again.is_empty(), "nothing kept the first answer");
    });
}

/// The guard that matters most: `check_sealing_key` accepts any block key from a database that
/// holds no generation ("a database before generations: any"). With `master_generations` dropped it
/// returned Ok and the next secret was sealed to whatever `blocks.box_pubkey` said - the
/// Turso-writer attack the guard exists against, one `drop table` away.
#[test]
fn x_ar3_n6_the_sealing_key_guard_is_not_off_on_a_database_without_generations() {
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let key = azlin_proto::keys::BoxKey::generate();
        run(
            &ctl,
            &format!(
                "insert into blocks(name, endpoint, box_pubkey, k, m, backend, created_at) values('b1', 'http://b1.test', '{}', 2, 1, 'local', 1)",
                key.public_b64()
            ),
        )
        .await;
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
        let block = ctl.block_by_name("b1").await.expect("the block row");
        ctl.check_sealing_key(&block)
            .await
            .expect("setup: the row's key is taken");
        run(&ctl, "drop table master_generations").await;
        let e = refused(
            ctl.check_sealing_key(&block).await,
            "the old code took the row's key from a database without generations",
        );
        assert_gap(&e, "master_generations");
    });
}

// ---- archive.rs: the review list -------------------------------------------------------------------------

/// `archive list` refused a missing `drive_archives` table by the engine's English and read a
/// missing COLUMN (a database one release behind) as a plain failure with no way out. Now both are
/// the schema gap's refusal, and the table applied again reads again.
#[test]
fn x_ar3_n6_the_archive_list_of_a_database_without_its_tables_refuses_as_a_gap() {
    use crate::ctl::archive::review;
    whole(|ctl| async move {
        let doc = review(&ctl).await.expect("setup: a whole database");
        assert!(doc.drives.is_empty(), "setup: no unpaid drive");
        run(
            &ctl,
            "alter table drive_archives rename column proof_at to proof_at_old",
        )
        .await;
        let e = refused(
            review(&ctl).await,
            "a column the list reads is missing: the old code answered a bare failure",
        );
        assert_gap(&e, "proof_at");
        run(&ctl, "drop table drive_archives").await;
        let e = refused(review(&ctl).await, "the table is gone");
        assert_gap(&e, "drive_archives");
        ctl.apply_schema().await.unwrap();
        assert!(review(&ctl).await.is_ok(), "the table is back");
    });
}

// ---- prices.rs: the signed book and what is sold ---------------------------------------------------------

/// `prices::book` read a missing `price_ladders` or `price_changes` as "nothing signed": the
/// operator's price tools showed the seeds' prices, and `ladder_tier_ids` made issuer keys for the
/// seeds' tiers only while a signed ladder's tiers stayed without one (REVIEW28 C6-13's failure, by a
/// table's name). Now both refuse, and the sold-quota read of a plan does the same.
#[test]
fn x_ar3_n6_the_signed_book_of_a_database_without_its_price_tables_refuses_never_nothing_signed() {
    use crate::ctl::prices::{book, ladder_tier_ids};
    whole(|ctl| async move {
        let (_, refusals) = book(&ctl, "trial")
            .await
            .expect("setup: a whole database with nothing signed");
        assert!(refusals.is_empty(), "setup");
        let seeds = ladder_tier_ids(&ctl, "trial")
            .await
            .expect("setup: nothing signed names the seeds' tiers");
        assert!(!seeds.is_empty(), "setup: the seeds' tiers");
        for table in ["price_ladders", "price_changes"] {
            run(&ctl, &format!("drop table {table}")).await;
            let e = refused(
                book(&ctl, "trial").await,
                "the table is gone: the old code read it as nothing signed",
            );
            assert_gap(&e, table);
            let e = refused(
                ladder_tier_ids(&ctl, "trial").await,
                "the keys' tiers were the seeds' from a book that did not read",
            );
            assert_gap(&e, table);
            // the schema is applied between two reads: the same call reads again
            ctl.apply_schema().await.unwrap();
            assert!(book(&ctl, "trial").await.is_ok(), "{table} is back");
        }
    });
}

/// The competitor tables and the operator's stored rates (and the quota sold, the drafts and the
/// capacity status) read through the same helper (it was `rows_or_empty`): a plan over a database
/// without them froze the built-in rates, or - for the quota sold - counted nothing as sold and
/// showed every tier open (K5's own comment above `sold`).
#[test]
fn x_ar3_n6_the_other_price_reads_refuse_on_a_missing_table_too() {
    use crate::ctl::prices::{competitor_tables, converter};
    whole(|ctl| async move {
        competitor_tables(&ctl, "trial")
            .await
            .expect("setup: nothing signed");
        converter(&ctl).await.expect("setup: the built-in rates");
        run(&ctl, "drop table competitor_tables").await;
        let e = refused(
            competitor_tables(&ctl, "trial").await,
            "no competitor table was read as none signed",
        );
        assert_gap(&e, "competitor_tables");
        run(&ctl, "drop table price_rates").await;
        let e = refused(
            converter(&ctl).await,
            "the operator's stored rates were read as none: the plan froze the built-in rates",
        );
        assert_gap(&e, "price_rates");
    });
}

/// `prices show` reads the capacity status and the drafts through the same helper: a database without
/// `capacity_status` showed "no capacity status" (the gate the token server wrote, read as never
/// written), one without `price_drafts` "no drafts". Both refuse now.
#[test]
fn x_ar3_n6_the_capacity_status_and_the_drafts_refuse_on_a_missing_table_too() {
    use crate::ctl::prices::{drafts, show};
    whole(|ctl| async move {
        show(&ctl, "trial")
            .await
            .expect("setup: a whole database shows");
        run(&ctl, "drop table capacity_status").await;
        let e = refused(
            show(&ctl, "trial").await,
            "the table is gone: the old code showed no capacity status",
        );
        assert_gap(&e, "capacity_status");
        ctl.apply_schema().await.unwrap();
        show(&ctl, "trial")
            .await
            .expect("the table is back: the same call shows again");
        run(&ctl, "drop table price_drafts").await;
        let e = refused(
            drafts(&ctl).await,
            "the table is gone: the old code listed no drafts",
        );
        assert_gap(&e, "price_drafts");
    });
}

// ---- ops.rs: the capacity plan ---------------------------------------------------------------------------

/// `capacity` read a database without `drives` as "no pool" and counted the pool's unsold quota as
/// sold. Now the plan refuses, and the table applied again plans again.
#[test]
fn x_ar3_n6_capacity_on_a_database_without_its_drives_refuses_and_does_not_count_the_pool_as_sold()
{
    whole(|ctl| async move {
        let ops = crate::ctl::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: Default::default(),
            http: crate::ctl::testing::http_client(),
            down_secs: azlin_proto::units::Secs::new(30),
            orders: Default::default(),
        };
        ops.capacity_doc().await.expect("setup: a whole database");
        run(&ops.ctl, "drop table drives").await;
        let e = refused(
            ops.capacity_doc().await,
            "the table is gone: the old code planned with no pool",
        );
        assert_gap(&e, "drives");
        ops.ctl.apply_schema().await.unwrap();
        ops.capacity_doc()
            .await
            .expect("the table is back: the same call plans again");
    });
}

// ---- bookkeeping.rs: the books ---------------------------------------------------------------------------

/// The annual return (`finance annual`) loads the books: a missing `books_journal` or `assets` was
/// read as "no records" and "no assets", so the year closed from the sales alone - no purchase
/// invoice, no write-off, a VAT payable that is too high - and said nothing. Now it refuses.
#[test]
fn x_ar3_n6_the_annual_return_of_a_database_without_its_books_refuses_never_empty_books() {
    use crate::ctl::bookkeeping::annual_cmd;
    whole(|ctl| async move {
        annual_cmd(&ctl, "trial", Some(2025))
            .await
            .expect("setup: a whole database");
        for table in ["books_journal", "assets"] {
            run(&ctl, &format!("drop table {table}")).await;
            let e = refused(
                annual_cmd(&ctl, "trial", Some(2025)).await,
                "the table is gone: the old code closed the year from the sales alone",
            );
            assert_gap(&e, table);
            ctl.apply_schema().await.unwrap();
            assert!(
                annual_cmd(&ctl, "trial", Some(2025)).await.is_ok(),
                "{table} is back"
            );
        }
    });
}

// ---- finance.rs: the tax journal, its settings and filings, its anchors ----------------------------------

/// The finance loaders read a missing tax table as an empty one (the journal "before the tax tables
/// exist"): a return, a DATEV export or a deadline from no sale. `finance post` planned "every event
/// is pending" over a journal that was not there. Now each refuses, and the plan of `post` with it.
#[test]
fn x_ar3_n6_the_finance_reads_of_a_database_without_the_tax_tables_refuse_never_an_empty_journal() {
    use crate::ctl::finance::{load_filings, load_journal, load_settings, post};
    whole(|ctl| async move {
        assert!(load_journal(&ctl, None, None).await.unwrap().is_empty());
        assert!(load_settings(&ctl).await.unwrap().is_empty());
        assert!(load_filings(&ctl).await.unwrap().is_empty());
        post(&ctl, true)
            .await
            .expect("setup: a plan over a whole database");
        run(&ctl, "drop table tax_journal").await;
        let e = refused(
            load_journal(&ctl, None, None).await,
            "the journal is gone: the old code read it as empty",
        );
        assert_gap(&e, "tax_journal");
        let e = refused(
            post(&ctl, true).await,
            "the old plan said every event is pending over a journal that is not there",
        );
        assert_gap(&e, "tax_journal");
        run(&ctl, "drop table tax_settings").await;
        let e = refused(load_settings(&ctl).await, "no settings is not a gap");
        assert_gap(&e, "tax_settings");
        run(&ctl, "drop table tax_filings").await;
        let e = refused(load_filings(&ctl).await, "no filings is not a gap");
        assert_gap(&e, "tax_filings");
        // the schema is applied between two reads: the same calls read again
        ctl.apply_schema().await.unwrap();
        assert!(load_journal(&ctl, None, None).await.unwrap().is_empty());
        assert!(load_settings(&ctl).await.unwrap().is_empty());
        assert!(load_filings(&ctl).await.unwrap().is_empty());
    });
}

/// `finance journal` checks the anchors of the filings. From a database whose `tax_filings` lacks its
/// anchor column it said "0 anchors checked" and verified - no proof the journal was never rewritten -
/// and from one without `operator_keys` it called every anchor signed by a key nobody registered.
/// Now both refuse with the way out.
#[test]
fn x_ar3_n6_the_anchors_check_of_a_database_without_what_it_reads_refuses_never_zero_checked() {
    use crate::ctl::finance::{filed, journal, FiledArgs};
    whole(|ctl| async move {
        let args = FiledArgs {
            kind: "ustva".into(),
            period: "2025-10".into(),
            ..FiledArgs::default()
        };
        filed(&ctl, "trial", &args, true, false)
            .await
            .expect("setup: a filing with its anchor");
        let doc = journal(&ctl, None, None).await.expect("setup");
        assert_eq!(doc.anchored, 1, "setup: the filing is anchored");
        run(
            &ctl,
            "alter table tax_filings rename column anchor to anchor_old",
        )
        .await;
        let e = refused(
            journal(&ctl, None, None).await,
            "the anchor column is gone: the old code checked no anchor and verified",
        );
        assert_gap(&e, "anchor");
        run(
            &ctl,
            "alter table tax_filings rename column anchor_old to anchor",
        )
        .await;
        assert_eq!(
            journal(&ctl, None, None)
                .await
                .expect("the column is back")
                .anchored,
            1
        );
        run(&ctl, "drop table operator_keys").await;
        let e = refused(
            journal(&ctl, None, None).await,
            "the keys' table is gone: the old code called the anchor forged",
        );
        assert_gap(&e, "operator_keys");
    });
}

// ---- class B: the two lenient looks, typed ---------------------------------------------------------------

/// backup.rs `existing_rows` (class B): a table the target lacks holds none of the export's rows -
/// the restore's guard asks "would this write over rows?", and a new empty database has no tables at
/// all (the restore makes them from the export's own schema). The typed look keeps it: a target with
/// no table of the export counts 0, one with a table and rows counts them (a populated database is
/// still refused by `may_restore`), and the missing table beside it does not hide them.
#[test]
fn x_ar3_n6_the_restore_count_reads_a_table_the_target_lacks_as_holding_no_rows() {
    use azlin_proto::backup::{Export, TableDump};
    let export_of = |names: &[&str]| Export {
        format: "azlin-export".into(),
        env: "trial".into(),
        made_at: 0,
        tables: names
            .iter()
            .map(|n| TableDump::new(n, vec!["id".into()], &[]))
            .collect(),
    };
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        let fresh = export_of(&["t_present", "t_absent"]);
        let n = crate::ctl::backup::existing_rows(&ctl.client, &fresh, false)
            .await
            .expect("a database with no table at all is fresh");
        assert_eq!(n, 0, "no table: no rows");
        run(&ctl, "create table t_present(id integer primary key)").await;
        run(&ctl, "insert into t_present(id) values(1), (2)").await;
        let n = crate::ctl::backup::existing_rows(&ctl.client, &fresh, false)
            .await
            .expect("one table there, one not");
        assert_eq!(
            n, 2,
            "the table that is there counts; the one that is not holds none"
        );
    });
}

/// schema.rs `found` (class B): a database without `schema_meta` is one made before versions
/// (tables, no version) or none at all (no table) - the gate's own question, asked before a schema
/// exists. The typed look keeps both answers.
#[test]
fn x_ar3_n6_found_reads_a_database_without_schema_meta_as_empty_or_from_before_versions() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        assert_eq!(found(&ctl).await.unwrap(), Found::Empty, "no tables at all");
        ctl.client.apply_schema(SCHEMA_SQL).await.unwrap();
        run(&ctl, "drop table schema_meta").await;
        assert_eq!(
            found(&ctl).await.unwrap(),
            Found::At {
                epoch: 0,
                version: 0
            },
            "tables from before versions"
        );
    });
}
