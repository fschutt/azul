//! The five asset record kinds on the database (`MemDb`, the real registry): what a change writes,
//! the dual write (the database first, then the file), the book read back, the sample register's
//! way in, and the asset pages' numbers against the same records read from files and from rows.
//! No window.

use std::{collections::BTreeMap, sync::Arc};

use azul_erp_core::{ErpDb, Val};
use azul_pim::write_queue::Write;
use chrono::NaiveDate;

use super::*;
use crate::{
    app::State,
    depreciation,
    fixtures_test::{ids, memdb, old_files},
    reports,
    store,
    views::{rows, spec, ViewKind},
};

/// The engine is parsed on 64 MiB of stack in a debug build (a thread of a test has 2 MiB): the body
/// of each test runs on a thread of that size, and what the test says in words is said on it.
macro_rules! big_test {
    ($(fn $name:ident() $body:block)*) => {
        $(
            #[test]
            fn $name() {
                crate::ui::jobs::on_engine_stack(|| {
                    let _words = crate::l10n::in_english();
                    $body
                })
                .expect("the test ran");
            }
        )*
    };
}

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 3).expect("a date")
}

/// A state whose book is the (empty) database's.
fn state_on(db: &Arc<dyn ErpDb>) -> State {
    let mut s = State::new(today());
    s.attach(Arc::clone(db), false);
    s.load_book(Book::default(), Vec::new());
    assert!(s.on_database);
    s
}

fn fill(s: &mut State, pairs: &[(&str, &str)]) {
    for (name, text) in pairs {
        s.set_value(name, text);
    }
}

/// The files the state has queued, taken into `into` (a delete removes the file).
fn take_files(s: &mut State, into: &mut BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let batch = s.queue.take().unwrap_or_default();
    s.queue.finish(Vec::new());
    let mut said = Vec::new();
    for write in batch {
        match write {
            Write::Put { key, bytes } => {
                said.push(format!("put {key}"));
                into.insert(key, bytes);
            }
            Write::Delete { key } => {
                said.push(format!("delete {key}"));
                into.remove(&key);
            }
        }
    }
    said.sort();
    said
}

fn sorted(book: &Book) -> Book {
    let mut book = book.clone();
    book.sort();
    book
}

/// The book in memory, the rows of the database and the record files say the same.
fn agree(s: &mut State, db: &Arc<dyn ErpDb>, files: &mut BTreeMap<String, Vec<u8>>) {
    take_files(s, files);
    let (from_rows, unread) = load_book(db.as_ref()).expect("the rows");
    assert!(unread.is_empty(), "{unread:?}");
    let listed: Vec<(String, Vec<u8>)> = files.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let (from_files, bad) = store::load(&listed);
    assert!(bad.is_empty(), "{bad:?}");
    let book = sorted(&s.book);
    assert_eq!(from_rows, book, "the rows of the database");
    assert_eq!(from_files, book, "the record files");
}

/// The text of a cell of the first row of `table` with `id`.
fn cell(db: &Arc<dyn ErpDb>, statement: &str, id: &str, column: &str) -> Val {
    let rows = db.run(statement, &[("id", Val::from(id))]).expect("the row");
    rows.get(0, column).cloned().unwrap_or(Val::Null)
}

big_test! {
    fn the_old_sample_register_written_to_the_database_reads_back_the_same_and_adds_up_the_same() {
        let db = memdb();
        let mut s = state_on(&db);
        let mut files = BTreeMap::new();
        let n = s.seed_sample(&mut ids());
        assert!(n > 20, "{n} records");
        agree(&mut s, &db, &mut files);
        assert_eq!(files.len(), n, "one file per record");

        let made = sorted(&crate::sample::book(today(), &mut ids()));
        let (read, _) = load_book(db.as_ref()).expect("the rows");
        assert_eq!(reports::totals(&read, today()), reports::totals(&made, today()));
        assert_eq!(reports::depreciation_by_year(&read, 2020, 2035), reports::depreciation_by_year(&made, 2020, 2035));
        for (a, b) in read.assets.iter().zip(&made.assets) {
            assert_eq!(depreciation::book_value_on(a, today()), depreciation::book_value_on(b, today()), "{}", a.number);
            assert_eq!(depreciation::schedule(a), depreciation::schedule(b), "{}", a.number);
        }
        assert!(reports::totals(&read, today()).cost > 0);
    }

    fn the_money_of_a_record_is_a_whole_number_of_minor_units_in_the_row() {
        let db = memdb();
        let mut s = state_on(&db);
        s.seed_sample(&mut ids());
        let a = s.book.asset_by_number("A-0001").expect("the first asset").clone();
        assert_eq!(cell(&db, "fixed_assets__get", &a.id, "acquisition_cost"), Val::Int(a.cost));
        assert_eq!(cell(&db, "fixed_assets__get", &a.id, "book_value"), Val::Int(a.cost));
        assert_eq!(cell(&db, "fixed_assets__get", &a.id, "acquisition_date"), Val::from(model::format_date(a.acquired)));
    }

    fn every_kind_made_edited_and_removed_through_the_forms_keeps_the_row_and_the_file_in_step() {
        let db = memdb();
        let mut s = state_on(&db);
        let mut files = BTreeMap::new();
        let mut mint = ids();

        // a category and a location
        s.open("/assets/categories/new");
        fill(&mut s, &[("name", "Tools")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        let tools = s.book.category_by_name("Tools").expect("the category").clone();
        s.open(&format!("/assets/categories/{}/edit", tools.id));
        fill(&mut s, &[("useful_life_years", "8")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        assert_eq!(s.book.category_by_name("Tools").map(|c| c.life_years), Some(8));
        s.open("/assets/locations/new");
        fill(&mut s, &[("name", "Home office")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        let office = s.book.location_by_name("Home office").expect("the location").clone();
        s.open(&format!("/assets/locations/{}/edit", office.id));
        fill(&mut s, &[("address", "Hauptstrasse 1")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);

        // an asset in them, then a change of its name and its cost
        s.open("/accounting/assets/new");
        fill(
            &mut s,
            &[
                ("name", "Drill press"),
                ("acquisition_cost", "1.596,64"),
                ("useful_life_years", "3"),
                ("category_id", tools.id.as_str()),
                ("location_id", office.id.as_str()),
            ],
        );
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        let drill = s.book.asset_by_number("A-0001").expect("the asset").clone();
        assert_eq!((drill.cost, drill.category.as_str()), (159_664, tools.id.as_str()));
        s.open(&format!("/accounting/assets/{}/edit", drill.id));
        fill(&mut s, &[("name", "Drill press, large"), ("acquisition_cost", "2.000,00")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        assert_eq!(cell(&db, "fixed_assets__get", &drill.id, "acquisition_cost"), Val::Int(200_000));
        assert_eq!(cell(&db, "fixed_assets__get", &drill.id, "book_value"), Val::Int(200_000), "the book value follows the cost");

        // maintenance, a check-out and its check-in, a disposal of a second asset
        s.open(&format!("/accounting/assets/{}/maintenance/new", drill.id));
        fill(&mut s, &[("kind", "REPAIR"), ("description", "New chuck"), ("cost", "45")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        s.open(&format!("/accounting/assets/{}/checkout", drill.id));
        fill(&mut s, &[("custodian", "Katherine Johnson"), ("due_date", "2026-10-31")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        assert_eq!(cell(&db, "fixed_assets__get", &drill.id, "status"), Val::from("CHECKED_OUT"));
        s.check_in(&drill.id);
        agree(&mut s, &db, &mut files);
        assert_eq!(cell(&db, "fixed_assets__get", &drill.id, "status"), Val::from("IN_USE"));
        s.open("/accounting/assets/new");
        fill(&mut s, &[("name", "Old lathe"), ("acquisition_cost", "500"), ("useful_life_years", "5")]);
        assert!(s.save_form(&mut mint));
        let lathe = s.book.asset_by_number("A-0002").expect("the second asset").clone();
        s.open(&format!("/accounting/assets/{}/dispose", lathe.id));
        fill(&mut s, &[("disposal_amount", "120")]);
        assert!(s.save_form(&mut mint));
        agree(&mut s, &db, &mut files);
        assert_eq!(cell(&db, "fixed_assets__get", &lathe.id, "status"), Val::from("DISPOSED"));
        assert_eq!(cell(&db, "fixed_assets__get", &lathe.id, "disposal_amount"), Val::Int(12_000));

        // the asset goes with its log and its check-outs, in the rows and in the files
        let before = files.len();
        s.delete_asset(&drill.id);
        agree(&mut s, &db, &mut files);
        assert_eq!(files.len(), before - 3, "the asset, its maintenance entry and its check-out");
        let counts = |table: &str| db.run(&format!("{table}__count"), &[]).expect("a count").rows[0][0].clone();
        assert_eq!(counts("fixed_assets"), Val::Int(1));
        assert_eq!(counts("maintenance_logs"), Val::Int(0));
        assert_eq!(counts("asset_checkouts"), Val::Int(0));
        assert_eq!(counts("asset_categories"), Val::Int(1));
    }

    fn an_import_writes_its_categories_locations_and_assets_in_one_transaction() {
        let db = memdb();
        let mut s = state_on(&db);
        let mut files = BTreeMap::new();
        s.start_import(
            "new.csv",
            "Bezeichnung;Kategorie;Anschaffungsdatum;Anschaffungskosten;Nutzungsdauer\n\
             Drill press;Tools;01.03.2026;2.400,00;8\n\
             Ladder;Ladders;02.03.2026;189,00;5\n",
        );
        assert_eq!(s.commit_import(&mut ids()), 2);
        agree(&mut s, &db, &mut files);
        assert_eq!(s.book.assets.len(), 2);
        assert_eq!(s.book.categories.len(), 2);
    }

    fn a_record_the_database_refuses_changes_nothing_and_the_form_says_why() {
        let db = memdb();
        let mut s = state_on(&db);
        let mut files = BTreeMap::new();
        // a row the book does not know (another window of the same database wrote it): its number is taken
        let other = Asset::new("other-1", "A-0001", "Written elsewhere", today(), 100, 1);
        write(&db, vec![Change::Put(Item::Asset(other))]).expect("the row");
        s.open("/accounting/assets/new");
        fill(&mut s, &[("name", "Laptop"), ("acquisition_cost", "1.596,64"), ("useful_life_years", "3")]);
        assert!(!s.save_form(&mut ids()));
        assert!(s.book.assets.is_empty(), "the book is as it was");
        assert!(take_files(&mut s, &mut files).is_empty(), "no file is written");
        let draft = s.form.as_ref().expect("the form stays open");
        let said: Vec<&str> = draft.problems.iter().map(|(_, why)| why.as_str()).collect();
        assert!(said.iter().any(|why| why.starts_with("The database did not take it")), "{said:?}");
        let counts = db.run("fixed_assets__count", &[]).expect("a count");
        assert_eq!(counts.rows[0][0], Val::Int(1), "only the other row is there");
    }

    fn a_change_of_two_records_is_all_or_nothing() {
        let db = memdb();
        let a = Asset::new("a-1", "A-0001", "Desk", today(), 100, 1);
        let b = Asset::new("a-2", "A-0001", "Chair", today(), 100, 1);
        let refused = apply(db.as_ref(), &[Change::Put(Item::Asset(a)), Change::Put(Item::Asset(b))]);
        assert!(refused.is_err(), "the second number is the first's");
        let counts = db.run("fixed_assets__count", &[]).expect("a count");
        assert_eq!(counts.rows[0][0], Val::Int(0), "the first was rolled back");
    }

    fn a_book_whose_database_is_gone_refuses_every_write() {
        let mut s = State::new(today());
        s.load(&[]);
        s.on_database = true;
        s.open("/assets/categories/new");
        fill(&mut s, &[("name", "Tools")]);
        assert!(!s.save_form(&mut ids()));
        assert!(s.book.categories.is_empty());
        assert_eq!(s.queue.pending(), 0);
        let said = &s.form.as_ref().expect("the form stays open").problems;
        assert!(said[0].1.contains("The database is not open"), "{said:?}");
    }

    fn a_first_start_empties_the_five_tables_and_queues_the_deletion_of_every_file() {
        let db = memdb();
        let mut s = state_on(&db);
        let mut files = BTreeMap::new();
        let n = s.seed_sample(&mut ids());
        agree(&mut s, &db, &mut files);
        s.reset();
        assert!(s.book.assets.is_empty());
        let said = take_files(&mut s, &mut files);
        assert_eq!(said.len(), n);
        assert!(said.iter().all(|line| line.starts_with("delete ")), "{said:?}");
        let (from_rows, unread) = load_book(db.as_ref()).expect("the rows");
        assert!(unread.is_empty());
        assert_eq!(from_rows, Book::default());
    }

    fn the_fixture_register_is_the_database_after_a_sample_load_and_the_same_without_one() {
        let db = memdb();
        let mut s = state_on(&db);
        let mut files = BTreeMap::new();
        let n = s.seed_fixture();
        assert_eq!(n, 28, "5 categories, 3 locations, 12 assets, 5 log entries, 3 check-outs");
        assert_eq!(s.book.assets.len(), 12);
        assert!(s.notice.contains("sample"), "{}", s.notice);
        agree(&mut s, &db, &mut files);
        assert_eq!(files.len(), 28);
        assert_eq!(s.seed_fixture(), 0, "not twice");

        // the same records without a database: from the packed text
        let mut plain = State::new(today());
        plain.load(&[]);
        assert_eq!(plain.seed_fixture(), 28);
        assert_eq!(plain.book, s.book);
        assert!(!plain.on_database);
        assert_eq!(plain.queue.pending(), 28);
    }

    fn the_sample_never_goes_into_a_database_that_holds_an_asset() {
        let db = memdb();
        let mut s = state_on(&db);
        s.seed_sample(&mut ids());
        let before = s.book.clone();
        assert!(put_sample(&db).is_err());
        assert_eq!(load_book(db.as_ref()).expect("the rows").0, sorted(&before));
    }

    fn the_packed_fixture_book_is_the_rows_the_sample_load_wrote() {
        let db = memdb();
        let book = put_sample(&db).expect("the sample");
        assert_eq!(book, fixture_book().expect("the packed fixture"));
        assert_eq!(book.assets.len(), 12);
        assert_eq!(book.checkouts.len(), 3);
        let first = book.asset_by_number("A-0001").expect("the first asset");
        assert_eq!((first.cost, first.life_years), (159_664, 3));
    }

    fn a_row_that_cannot_be_read_is_named_and_the_rest_is_read() {
        let db = memdb();
        let good = Asset::new("a-1", "A-0001", "Desk", today(), 100, 1);
        write(&db, vec![Change::Put(Item::Asset(good.clone()))]).expect("the good row");
        db.run(
            "fixed_assets__insert",
            &[
                ("id", Val::from("a-2")),
                ("asset_number", Val::from("A-0002")),
                ("name", Val::from("Odd")),
                ("acquisition_date", Val::from("2026-01-01")),
                ("acquisition_cost", Val::Int(100)),
                ("useful_life_years", Val::Int(1)),
                ("depreciation_method", Val::from("STRAIGHT_LINE")),
                ("status", Val::from("ARCHIVED")),
            ],
        )
        .expect("the odd row");
        let (book, unread) = load_book(db.as_ref()).expect("the rows");
        assert_eq!(book.assets, [good]);
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].key, "fixed_assets/a-2");
        assert!(unread[0].reason.contains("ARCHIVED"), "{}", unread[0].reason);
    }

    fn the_asset_pages_list_the_same_records_before_and_after_the_move_into_the_database() {
        let files = old_files();
        // before: the files are the book
        let mut before = State::new(today());
        before.load(&files);
        // after: the files moved in once, the book read from the rows
        let db = memdb();
        let first = read_assets(db.as_ref(), &files, false).expect("the first read");
        let report = first.migration.as_ref().expect("a migration");
        assert!(report.ran);
        assert!(report.skipped.is_empty(), "{:?}", report.skipped);
        assert_eq!(report.counts.assets, before.book.assets.len());
        assert_eq!(report.counts.total(), files.len());
        let mut after = State::new(today());
        after.attach(Arc::clone(&db), false);
        after.load_book(first.book, first.skipped);
        assert_eq!(after.book, before.book, "the records");
        // every page of the five kinds lists the same rows with the same cells
        let mut pages = 0;
        let mut listed_kinds: Vec<store::Kind> = Vec::new();
        for (id, view) in &before.views.views {
            let Some(kind) = view.kind_of_records().filter(|_| view.kind == ViewKind::Table) else {
                continue;
            };
            let columns = spec::columns(view, &before.labels);
            let listed = rows::grid(kind, &columns, None, &before.ctx());
            let moved = rows::grid(kind, &columns, None, &after.ctx());
            // the sort values of a text column are NaN, which is no value to compare: the Debug text is
            assert_eq!(format!("{moved:?}"), format!("{listed:?}"), "the page {id}");
            if !listed.is_empty() && !listed_kinds.contains(&kind) {
                listed_kinds.push(kind);
            }
            pages += 1;
        }
        assert!(pages >= 5, "{pages} pages");
        assert_eq!(listed_kinds.len(), 5, "every kind has a page with rows: {listed_kinds:?}");
        assert_eq!(reports::totals(&after.book, today()), reports::totals(&before.book, today()));
        // the second start finds the assets and moves nothing
        let second = read_assets(db.as_ref(), &files, false).expect("the second read");
        let report = second.migration.as_ref().expect("a migration that did not run");
        assert!(!report.ran);
        assert_eq!(second.book, after.book);
    }

    fn a_database_that_has_assets_is_not_touched_by_the_old_files() {
        let db = memdb();
        let mut s = state_on(&db);
        s.seed_fixture();
        let before = s.book.clone();
        let read = read_assets(db.as_ref(), &old_files(), true).expect("the read");
        assert!(read.migration.as_ref().is_some_and(|m| !m.ran));
        assert!(read.sampled.is_none(), "the sample is for an empty register");
        assert_eq!(read.book, sorted(&before));
    }

    fn the_sample_flag_puts_the_fixture_in_after_the_files_when_there_is_nothing_to_move() {
        let db = memdb();
        let read = read_assets(db.as_ref(), &[], true).expect("the read");
        assert!(read.migration.is_none());
        let counts = read.sampled.expect("the sample was put in");
        assert_eq!((counts.assets, counts.total()), (12, 28));
        assert_eq!(read.book.assets.len(), 12);
    }
}
