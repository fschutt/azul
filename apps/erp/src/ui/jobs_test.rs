//! What the database jobs ask for, without a thread: the tables the sidebar counts for who is
//! signed in. No window.

use super::*;
use crate::fixtures_test::erp;

#[test]
fn an_administrator_has_the_tables_of_every_listed_page_counted_once() {
    let _words = crate::l10n::in_english();
    let s = erp();
    let tables = count_tables(&s);
    assert!(tables.len() > 20, "{} tables", tables.len());
    assert!(tables.iter().any(|t| t == "users"));
    let mut sorted = tables.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, tables, "each table once, in order");
    assert!(tables.iter().all(|t| !t.contains(' ') && !t.is_empty()), "{tables:?}");
}

#[test]
fn nobody_signed_in_counts_nothing_and_a_narrow_role_counts_less() {
    let _words = crate::l10n::in_english();
    let mut s = erp();
    let all = count_tables(&s);
    let permissions = s.state.catalog.all_permissions();
    s.access.session = Some(azul_erp_glue::ctx::Session::new(
        "usr-test",
        "warehouse",
        crate::auth::seed_permissions("warehouse", &permissions),
        0,
    ));
    let some = count_tables(&s);
    assert!(!some.is_empty() && some.len() < all.len(), "{} of {}", some.len(), all.len());
    assert!(some.iter().all(|t| all.contains(t)));
    s.access.sign_out();
    assert!(count_tables(&s).is_empty());
}

#[test]
fn the_set_up_offers_the_language_of_the_system() {
    let _words = crate::l10n::in_english();
    assert_eq!(default_language(), "en");
}

#[test]
fn a_list_is_idle_until_it_is_asked_for() {
    let page = GenericPage::default();
    assert!(page.page.is_empty());
    assert!(matches!(page.status, ListStatus::Idle));
}

// ==== The first read of the asset records ====

/// The engine is parsed on 64 MiB of stack in a debug build (a thread of a test has 2 MiB).
macro_rules! big_test {
    ($(fn $name:ident() $body:block)*) => {
        $(
            #[test]
            fn $name() {
                on_engine_stack(|| {
                    let _words = crate::l10n::in_english();
                    $body
                })
                .expect("the test ran");
            }
        )*
    };
}

/// A window that has not read its records yet, signed in, the database open.
fn unread(sample: bool, db: Option<Arc<dyn ErpDb>>) -> Erp {
    let state = crate::app::State::new(crate::fixtures_test::today());
    let mut s = crate::fixtures_test::signed_in(Erp::new(azul::prelude::RefAny::new(()), state, sample, (1280.0, 800.0)));
    s.state.db = db.clone();
    s.db = db;
    s
}

/// What the thread of the first read answers.
fn answer(s: &Erp) -> Result<AssetsRead, String> {
    let db = s.db.clone().expect("a database");
    asset_db::read_assets(db.as_ref(), s.files.as_deref().unwrap_or_default(), s.sample)
}

#[test]
fn the_first_read_is_due_once_the_database_is_open_and_the_files_are_in() {
    let _words = crate::l10n::in_english();
    let db = on_engine_stack(crate::fixtures_test::memdb).expect("a database");
    let mut s = unread(false, None);
    assert!(assets_job(&mut s).is_none(), "no database and no files");
    s.files = Some(Vec::new());
    assert!(assets_job(&mut s).is_none(), "no database");
    s.db = Some(Arc::clone(&db));
    s.files = None;
    assert!(assets_job(&mut s).is_none(), "no files");
    s.files = Some(Vec::new());
    let (_, job) = assets_job(&mut s).expect("the read is due");
    assert!(matches!(job, DbJob::Assets { epoch: 0, sample: false, .. }));
    assert!((s.assets_loading, s.running) == (true, 1));
    assert!(assets_job(&mut s).is_none(), "one read at a time");
    s.state.loaded = true;
    s.assets_loading = false;
    assert!(assets_job(&mut s).is_none(), "the records are in");
}

big_test! {
    fn the_old_files_are_moved_in_once_and_the_book_is_the_database() {
        let db = crate::fixtures_test::memdb();
        let files = crate::fixtures_test::old_files();
        let mut s = unread(false, Some(Arc::clone(&db)));
        s.files = Some(files.clone());
        let result = answer(&s);
        assets_reply(&mut s, 0, result);
        assert!(s.state.loaded && s.state.on_database);
        assert!(s.files.is_none());
        assert_eq!(s.state.book, crate::store::load(&files).0, "the same records as the files held");
        assert!(s.state.notice.starts_with("The old record files are in the database: 12 assets"), "{}", s.state.notice);
        // the note in the data tree says what was moved, and nothing else is written
        let batch = s.state.queue.take().expect("the note");
        let keys: Vec<&str> = batch.iter().map(azul_pim::write_queue::Write::key).collect();
        assert_eq!(keys, ["erp/migrated-to-db.json"]);
        let azul_pim::write_queue::Write::Put { bytes, .. } = &batch[0] else { panic!("a put") };
        let note: serde_json::Value = serde_json::from_slice(bytes).expect("a JSON note");
        assert_eq!(note["format"], "azerp.migrated-to-db");
        assert_eq!((note["assets"].as_u64(), note["skipped"].as_u64()), (Some(12), Some(0)));
        assert!(note["device"].as_str().is_some_and(azul_erp_sync::hlc::valid_device_id));
    }

    fn a_second_start_finds_the_assets_and_writes_no_note() {
        let db = crate::fixtures_test::memdb();
        let files = crate::fixtures_test::old_files();
        let mut first = unread(false, Some(Arc::clone(&db)));
        first.files = Some(files.clone());
        let result = answer(&first);
        assets_reply(&mut first, 0, result);
        let mut second = unread(false, Some(Arc::clone(&db)));
        second.files = Some(files);
        let result = answer(&second);
        assets_reply(&mut second, 0, result);
        assert_eq!(second.state.book, first.state.book);
        assert!(second.state.queue.take().is_none(), "nothing to write");
        assert!(second.state.notice.is_empty(), "{}", second.state.notice);
    }

    fn a_file_that_cannot_be_moved_is_named_in_the_note_and_the_status() {
        let db = crate::fixtures_test::memdb();
        let mut files = crate::fixtures_test::old_files();
        files.push(("erp/assets/broken.json".to_string(), b"{".to_vec()));
        let mut s = unread(false, Some(db));
        s.files = Some(files);
        let result = answer(&s);
        assets_reply(&mut s, 0, result);
        assert!(s.state.notice.contains("Files left out: 1."), "{}", s.state.notice);
        let batch = s.state.queue.take().expect("the note");
        let azul_pim::write_queue::Write::Put { bytes, .. } = &batch[0] else { panic!("a put") };
        let note: serde_json::Value = serde_json::from_slice(bytes).expect("a JSON note");
        assert_eq!(note["skipped"].as_u64(), Some(1));
    }

    fn the_sample_flag_puts_the_fixture_into_an_empty_database_and_the_files_follow() {
        let db = crate::fixtures_test::memdb();
        let mut s = unread(true, Some(db));
        s.files = Some(Vec::new());
        let result = answer(&s);
        assets_reply(&mut s, 0, result);
        assert_eq!(s.state.book.assets.len(), 12);
        assert!(s.state.on_database);
        assert_eq!(s.state.queue.pending(), 28, "a file for every record");
        assert!(s.state.notice.contains("sample"), "{}", s.state.notice);
    }

    fn a_database_that_cannot_be_read_leaves_the_files_as_the_book_for_this_run() {
        let db = crate::fixtures_test::memdb();
        let files = crate::fixtures_test::old_files();
        let mut s = unread(true, Some(db));
        s.files = Some(files.clone());
        assets_reply(&mut s, 0, Err("the file is locked".to_string()));
        assert!(s.state.loaded);
        assert!(!s.state.on_database, "the writes go to the files alone");
        assert_eq!(s.state.book.assets.len(), 12);
        assert!(s.state.notice.contains("the file is locked"), "{}", s.state.notice);
        assert_eq!(s.state.book, crate::store::load(&files).0);
    }

    fn an_answer_for_an_older_start_is_ignored_and_the_database_is_emptied_after_it() {
        let db = crate::fixtures_test::memdb();
        let mut s = unread(false, Some(Arc::clone(&db)));
        s.files = Some(crate::fixtures_test::old_files());
        let (_, job) = assets_job(&mut s).expect("the read is due");
        let DbJob::Assets { epoch, .. } = job else { panic!("the first read") };
        let result = answer(&s);
        // a first start came while the records were read
        s.fresh();
        assert!(s.reset_pending);
        assets_reply(&mut s, epoch, result);
        assert!(s.state.book.assets.is_empty());
        assert!(!s.reset_pending);
        let (rows, _) = asset_db::load_book(db.as_ref()).expect("the rows");
        assert!(rows.assets.is_empty(), "what the read moved in is gone");
    }

    fn a_first_start_empties_the_database_and_one_before_the_database_opened_does_it_when_it_opens() {
        let db = crate::fixtures_test::memdb();
        let mut seeded = crate::app::State::new(crate::fixtures_test::today());
        seeded.attach(Arc::clone(&db), false);
        seeded.load_book(crate::store::Book::default(), Vec::new());
        assert!(seeded.seed_fixture() > 0);
        let (held, _) = asset_db::load_book(db.as_ref()).expect("the rows");
        assert_eq!(held.assets.len(), 12);
        // the database is open: a first start empties it
        let mut s = unread(false, Some(Arc::clone(&db)));
        s.fresh();
        assert!(s.state.loaded && s.state.on_database && !s.reset_pending);
        let (rows, _) = asset_db::load_book(db.as_ref()).expect("the rows");
        assert_eq!(rows, crate::store::Book::default());
        // the database is not open yet: it is emptied when it is
        seeded.book = crate::store::Book::default();
        assert!(seeded.seed_fixture() > 0);
        let (held, _) = asset_db::load_book(db.as_ref()).expect("the rows");
        assert_eq!(held.assets.len(), 12);
        let mut early = unread(false, None);
        early.fresh();
        assert!(early.state.loaded && !early.state.on_database && early.reset_pending);
        early.state.attach(Arc::clone(&db), std::mem::take(&mut early.reset_pending));
        assert!(early.state.on_database);
        let (rows, _) = asset_db::load_book(db.as_ref()).expect("the rows");
        assert_eq!(rows, crate::store::Book::default());
    }
}
