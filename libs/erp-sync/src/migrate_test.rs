use super::*;

use azul_erp_core::mem_db::MemDb;
use azul_erp_core::registry::Registry;
use serde_json::{json, Value};

/// The engine is parsed on 64 MiB of stack in a debug build (a test thread has 2 MiB): the body of a
/// test that opens a database runs on a thread of that size.
fn on_big_stack<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    match std::thread::Builder::new().stack_size(64 << 20).spawn(body) {
        Ok(handle) => handle.join().unwrap_or_else(|_| panic!("the test thread stopped")),
        Err(e) => panic!("the test thread could not be made: {e}"),
    }
}

fn database() -> MemDb {
    let registry = Registry::embedded().unwrap_or_else(|e| panic!("the packed registry: {e}"));
    MemDb::new(registry).unwrap_or_else(|e| panic!("the database: {e}"))
}

fn file(kind: Kind, id: &str, fields: Value) -> (String, Vec<u8>) {
    let mut body = fields;
    body["format"] = json!(kind.format());
    body["version"] = json!(1);
    body["id"] = json!(id);
    (format!("erp/{}/{id}.json", kind.folder()), serde_json::to_vec_pretty(&body).unwrap_or_default())
}

fn asset(id: &str, number: &str, extra: Value) -> (String, Vec<u8>) {
    let mut fields = json!({
        "asset_number": number, "name": format!("Asset {number}"), "acquisition_date": "2026-01-15", "acquisition_cost": "1596.64",
        "useful_life_years": 3
    });
    if let (Some(base), Some(more)) = (fields.as_object_mut(), extra.as_object()) {
        base.extend(more.clone());
    }
    file(Kind::Asset, id, fields)
}

/// Five kinds: 2 categories, 2 locations, 3 assets, 2 maintenance entries, 2 check-outs, and the files of the
/// tree that are no records.
fn full_set() -> Vec<(String, Vec<u8>)> {
    vec![
        file(Kind::Category, "c1", json!({"name": "IT equipment", "useful_life_years": 3})),
        file(Kind::Category, "c2", json!({"name": "Vehicles", "useful_life_years": 6, "depreciation_method": "DECLINING_BALANCE", "notes": "Cars"})),
        file(Kind::Location, "l1", json!({"name": "Head office", "address": "Musterstr. 1"})),
        file(Kind::Location, "l2", json!({"name": "Warehouse"})),
        asset("a1", "A-0001", json!({"category_id": "c1", "location_id": "l1", "status": "CHECKED_OUT", "custodian": "Ada"})),
        asset("a2", "A-0002", json!({"category_id": "c2", "depreciation_method": "DECLINING_BALANCE", "declining_rate_bp": 2500,
                                      "disposal_date": "2026-06-30", "disposal_amount": "250.50", "status": "DISPOSED"})),
        asset("a3", "A-0003", json!({"residual_value": "100", "notes": "Line one\nline two", "maintenance_interval_months": 12})),
        file(Kind::Maintenance, "m1", json!({"asset_id": "a1", "date": "2026-03-01", "kind": "REPAIR", "description": "New screen", "cost": "89.90", "performed_by": "Shop"})),
        file(Kind::Maintenance, "m2", json!({"asset_id": "a3", "date": "2026-04-01"})),
        file(Kind::Checkout, "k1", json!({"asset_id": "a1", "custodian": "Ada", "checked_out": "2026-02-01", "due_date": "2026-02-28"})),
        file(Kind::Checkout, "k2", json!({"asset_id": "a3", "custodian": "Grace", "checked_out": "2026-01-02", "checked_in": "2026-01-10", "note": "back"})),
        ("erp/settings.json".to_string(), b"{\"theme\":\"flat\"}".to_vec()),
        ("erp/exports/assets-2026-10-03.csv".to_string(), b"a,b\n".to_vec()),
        ("erp/changes/dev-1/000000000001.json".to_string(), b"{}".to_vec()),
    ]
}

fn get(db: &MemDb, table: &str, id: &str) -> azul_erp_core::Rows {
    db.run(&format!("{table}__get"), &[("id", Val::from(id))]).unwrap_or_else(|e| panic!("{table}__get {id}: {e}"))
}

fn total(db: &MemDb, table: &str) -> i64 {
    match db.run(&format!("{table}__count"), &[]).unwrap_or_else(|e| panic!("{e}")).get(0, "total") {
        Some(Val::Int(n)) => *n,
        other => panic!("{table}: {other:?}"),
    }
}

#[test]
fn a_record_file_set_of_every_kind_is_migrated_and_the_report_counts_each_kind() {
    on_big_stack(|| {
        let db = database();
        let files = full_set();
        let report = migrate_assets(&db, &files).unwrap_or_else(|e| panic!("{e}"));
        assert!(report.ran);
        assert_eq!(
            report.counts,
            KindCounts { categories: 2, locations: 2, assets: 3, maintenance: 2, checkouts: 2 },
            "{report:?}"
        );
        assert_eq!(report.migrated, 11);
        assert!(report.skipped.is_empty() && report.notes.is_empty() && report.already == 0);
        assert_eq!(
            report.text(),
            "3 assets, 2 categories, 2 locations, 2 maintenance entries, 2 check-outs imported; 0 skipped"
        );
        for (table, n) in [("asset_categories", 2), ("asset_locations", 2), ("fixed_assets", 3), ("maintenance_logs", 2), ("asset_checkouts", 2)] {
            assert_eq!(total(&db, table), n, "{table}");
        }

        let a1 = get(&db, "fixed_assets", "a1");
        assert_eq!(a1.get(0, "asset_number"), Some(&Val::from("A-0001")));
        assert_eq!(a1.get(0, "acquisition_cost"), Some(&Val::Int(159_664)));
        assert_eq!(a1.get(0, "book_value"), Some(&Val::Int(159_664)));
        assert_eq!(a1.get(0, "status"), Some(&Val::from("CHECKED_OUT")));
        assert_eq!(a1.get(0, "custodian"), Some(&Val::from("Ada")));
        assert_eq!(a1.get(0, "category_id"), Some(&Val::from("c1")));
        assert_eq!(a1.get(0, "serial_number"), Some(&Val::Null));
        let a2 = get(&db, "fixed_assets", "a2");
        assert_eq!(a2.get(0, "disposal_amount"), Some(&Val::Int(25_050)));
        assert_eq!(a2.get(0, "declining_rate_bp"), Some(&Val::Int(2500)));
        let a3 = get(&db, "fixed_assets", "a3");
        assert_eq!(a3.get(0, "residual_value"), Some(&Val::Int(10_000)));
        assert_eq!(a3.get(0, "notes"), Some(&Val::from("Line one\nline two")));
        let m1 = get(&db, "maintenance_logs", "m1");
        assert_eq!(m1.get(0, "cost"), Some(&Val::Int(8_990)));
        assert_eq!(m1.get(0, "kind"), Some(&Val::from("REPAIR")));
        assert_eq!(m1.get(0, "performed_by"), Some(&Val::from("Shop")));
        let m2 = get(&db, "maintenance_logs", "m2");
        assert_eq!(m2.get(0, "description"), Some(&Val::from("")), "the description is NOT NULL");
        assert_eq!(m2.get(0, "kind"), Some(&Val::from("SERVICE")));
        let k1 = get(&db, "asset_checkouts", "k1");
        assert_eq!(k1.get(0, "checked_in"), Some(&Val::Null), "an open check-out has no return day");
        assert_eq!(k1.get(0, "due_date"), Some(&Val::from("2026-02-28")));
        let c2 = get(&db, "asset_categories", "c2");
        assert_eq!(c2.get(0, "depreciation_method"), Some(&Val::from("DECLINING_BALANCE")));
        db.integrity_check().unwrap_or_else(|e| panic!("{e}"));
    });
}

#[test]
fn a_broken_file_is_skipped_with_its_reason_and_the_rest_is_migrated() {
    on_big_stack(|| {
        let db = database();
        let mut files = full_set();
        files.push(("erp/assets/broken.json".to_string(), b"{ nope".to_vec()));
        files.push(("erp/assets/someone-else.json".to_string(), asset("a9", "A-0009", json!({})).1));
        files.push(file(Kind::Maintenance, "m9", json!({"asset_id": "nobody", "date": "2026-03-01"})));
        let report = migrate_assets(&db, &files).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(report.counts.assets, 3);
        assert_eq!(report.counts.maintenance, 2);
        let skipped: Vec<&str> = report.skipped.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(skipped, ["erp/assets/broken.json", "erp/assets/someone-else.json", "erp/maintenance/m9.json"]);
        assert!(report.skipped[0].1.starts_with("not a JSON file ("), "{:?}", report.skipped[0]);
        assert_eq!(report.skipped[1].1, "its id is not its file's name");
        assert_eq!(report.skipped[2].1, "its asset nobody is not among the records");
        let text = report.text();
        assert!(text.starts_with("3 assets, 2 categories, 2 locations, 2 maintenance entries, 2 check-outs imported; 3 skipped\n"), "{text}");
        assert!(text.contains("\n  erp/assets/broken.json: not a JSON file"), "{text}");
        assert_eq!(total(&db, "fixed_assets"), 3);
    });
}

#[test]
fn a_second_run_does_nothing() {
    on_big_stack(|| {
        let db = database();
        let files = full_set();
        let first = migrate_assets(&db, &files).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(first.migrated, 11);
        let second = migrate_assets(&db, &files).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(second, MigrationReport::default());
        assert!(!second.ran);
        assert_eq!(second.text(), "the database holds assets already; no file was read");
        assert_eq!(total(&db, "fixed_assets"), 3);
        assert_eq!(total(&db, "maintenance_logs"), 2);
        assert_eq!(total(&db, "asset_categories"), 2);
    });
}

#[test]
fn the_same_rows_inserted_again_are_counted_as_there_already() {
    on_big_stack(|| {
        let db = database();
        let mut tables = TableMap::new();
        let records = records::read_files(&full_set());
        for kind in Kind::ALL {
            tables.insert(kind.table().to_string(), records.of(kind).iter().map(|r| r.row.clone()).collect());
        }
        let (first, there) = insert_rows(&db, &tables).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((first.total(), there), (11, 0));
        let (second, there) = insert_rows(&db, &tables).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((second.total(), there), (0, 11), "ON CONFLICT DO NOTHING: nothing is written, nothing fails");
        assert_eq!(total(&db, "fixed_assets"), 3);
    });
}

#[test]
fn a_database_that_has_assets_is_not_touched() {
    on_big_stack(|| {
        let db = database();
        db.run(
            "assets_create_fixed_asset",
            &[
                ("id", Val::from("mine")),
                ("asset_number", Val::from("A-9999")),
                ("name", Val::from("Already here")),
                ("acquisition_date", Val::from("2026-01-01")),
                ("acquisition_cost", Val::Int(1000)),
                ("useful_life_years", Val::Int(3)),
                ("depreciation_method", Val::from("STRAIGHT_LINE")),
                ("book_value", Val::Int(1000)),
            ],
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let report = migrate_assets(&db, &full_set()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(report, MigrationReport::default());
        assert_eq!(total(&db, "fixed_assets"), 1);
        assert_eq!(total(&db, "asset_categories"), 0, "not even the categories are read");
        assert_eq!(get(&db, "fixed_assets", "mine").get(0, "name"), Some(&Val::from("Already here")));
    });
}

#[test]
fn a_category_that_is_there_already_is_left_as_it_is() {
    on_big_stack(|| {
        let db = database();
        db.run("asset_categories__insert", &[("id", Val::from("c1")), ("name", Val::from("Renamed here"))]).unwrap_or_else(|e| panic!("{e}"));
        let report = migrate_assets(&db, &full_set()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(report.counts.categories, 1);
        assert_eq!(report.already, 1);
        assert_eq!(get(&db, "asset_categories", "c1").get(0, "name"), Some(&Val::from("Renamed here")));
        assert_eq!(total(&db, "asset_categories"), 2);
    });
}

#[test]
fn files_with_no_record_in_them_migrate_nothing() {
    on_big_stack(|| {
        let db = database();
        let report = migrate_assets(&db, &[]).unwrap_or_else(|e| panic!("{e}"));
        assert!(report.ran);
        assert_eq!(report.migrated, 0);
        assert_eq!(report.text(), "no records imported; 0 skipped");
        let only_other = [("erp/settings.json".to_string(), b"{}".to_vec())];
        assert_eq!(migrate_assets(&db, &only_other).unwrap_or_else(|e| panic!("{e}")).migrated, 0);
    });
}

#[test]
fn the_marker_says_the_counts_the_device_and_the_day() {
    on_big_stack(|| {
        let db = database();
        let mut files = full_set();
        files.push(("erp/assets/broken.json".to_string(), b"{".to_vec()));
        let report = migrate_assets(&db, &files).unwrap_or_else(|e| panic!("{e}"));
        let (key, bytes) = marker(&report, "dev-1", "2026-12-12");
        assert_eq!(key, "erp/migrated-to-db.json");
        assert_eq!(parse_key(&key), None, "the marker is no record");
        let note: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        assert_eq!(note["format"], "azerp.migrated-to-db");
        assert_eq!(note["device"], "dev-1");
        assert_eq!(note["date"], "2026-12-12");
        assert_eq!((note["assets"].as_u64(), note["categories"].as_u64(), note["locations"].as_u64()), (Some(3), Some(2), Some(2)));
        assert_eq!((note["maintenance"].as_u64(), note["checkouts"].as_u64(), note["skipped"].as_u64()), (Some(2), Some(2), Some(1)));
    });
}

/// A small fixture in the form of `fixtures/*.json`, with a ledger in it.
fn mini_fixture() -> String {
    json!({
        "chart_of_accounts": [{"id": "acc-1", "account_code": "0420", "name": "Equipment"}],
        "users": [{"id": "u1", "email": "x@example.test"}],
        "asset_categories": [{"id": "ac1", "name": "IT", "useful_life_years": 3, "depreciation_method": "STRAIGHT_LINE"}],
        "asset_locations": [{"id": "al1", "name": "Office", "address": null}],
        "fixed_assets": [{
            "id": "fa1", "asset_number": "A-0001", "name": "Laptop", "category_id": "ac1", "location_id": "al1",
            "acquisition_date": "2025-01-15", "acquisition_cost": 159664, "useful_life_years": 3, "depreciation_method": "STRAIGHT_LINE",
            "book_value": 106443, "accumulated_depreciation": 53221, "asset_account_id": "acc-1", "cost_center_id": null,
            "depreciation_account_id": "acc-1", "accumulated_depreciation_account_id": "acc-1"
        }],
        "maintenance_logs": [{"id": "ml1", "asset_id": "fa1", "maintenance_date": "2026-03-17", "description": "Toner", "cost": 18900, "kind": "SERVICE"}],
        "asset_checkouts": [{"id": "ck1", "asset_id": "fa1", "custodian": "Ida", "checked_out": "2026-08-24", "due_date": "2026-09-23", "checked_in": null}],
    })
    .to_string()
}

#[test]
fn the_sample_puts_the_asset_part_of_a_fixture_into_an_empty_database() {
    on_big_stack(|| {
        let db = database();
        let report = load_sample(&db, &mini_fixture()).unwrap_or_else(|e| panic!("{e}"));
        assert!(report.ran);
        assert_eq!(report.counts, KindCounts { categories: 1, locations: 1, assets: 1, maintenance: 1, checkouts: 1 });
        assert_eq!(total(&db, "users"), 0, "the people stay out: the first-run set-up still comes first");
        assert_eq!(total(&db, "chart_of_accounts"), 0, "no ledger");
        let row = get(&db, "fixed_assets", "fa1");
        assert_eq!(row.get(0, "asset_account_id"), Some(&Val::Null), "a sample has no ledger accounts");
        assert_eq!(row.get(0, "accumulated_depreciation"), Some(&Val::Int(53_221)));
        db.integrity_check().unwrap_or_else(|e| panic!("{e}"));
        let again = load_sample(&db, &mini_fixture()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(again, SampleReport::default(), "a second load does nothing");
        assert_eq!(total(&db, "fixed_assets"), 1);
    });
}

#[test]
fn the_sample_does_not_load_into_a_database_that_holds_an_asset() {
    on_big_stack(|| {
        let db = database();
        db.run(
            "fixed_assets__insert",
            &[
                ("id", Val::from("mine")),
                ("asset_number", Val::from("A-9999")),
                ("name", Val::from("Mine")),
                ("acquisition_date", Val::from("2026-01-01")),
                ("acquisition_cost", Val::Int(1000)),
                ("useful_life_years", Val::Int(3)),
                ("depreciation_method", Val::from("STRAIGHT_LINE")),
                ("book_value", Val::Int(1000)),
            ],
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(load_sample(&db, &mini_fixture()).unwrap_or_else(|e| panic!("{e}")), SampleReport::default());
        assert_eq!(total(&db, "fixed_assets"), 1);
        assert_eq!(total(&db, "asset_categories"), 0, "nothing of the sample went in");
    });
}

#[test]
fn the_sample_goes_in_beside_a_category_the_user_made() {
    on_big_stack(|| {
        let db = database();
        db.run("asset_categories__insert", &[("id", Val::from("mine")), ("name", Val::from("Mine"))]).unwrap_or_else(|e| panic!("{e}"));
        let report = load_sample(&db, &mini_fixture()).unwrap_or_else(|e| panic!("{e}"));
        assert!(report.ran);
        assert_eq!(total(&db, "asset_categories"), 2);
        assert_eq!(total(&db, "fixed_assets"), 1);
    });
}

#[test]
fn a_text_that_is_no_fixture_is_a_format_error() {
    on_big_stack(|| {
        let db = database();
        match load_sample(&db, "[1, 2]") {
            Err(MigrateError::Format { file, .. }) => assert_eq!(file, "the sample"),
            other => panic!("{other:?}"),
        }
        let mut tables = TableMap::new();
        tables.insert("users".to_string(), Vec::new());
        match insert_rows(&db, &tables) {
            Err(MigrateError::Format { file, why }) => assert_eq!((file.as_str(), why.as_str()), ("users", "it is no asset table")),
            other => panic!("{other:?}"),
        }
    });
}

#[test]
fn the_packed_fixture_loads_its_asset_part() {
    on_big_stack(|| {
        let db = database();
        let report = load_sample(&db, azul_erp_core::fixtures::MUSTERMANN_JSON).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(report.counts, KindCounts { categories: 5, locations: 3, assets: 12, maintenance: 5, checkouts: 3 });
        db.integrity_check().unwrap_or_else(|e| panic!("{e}"));
    });
}

#[test]
fn an_error_says_what_is_wrong_in_a_sentence() {
    let format = MigrateError::Format { file: "a.json".to_string(), why: "it is not JSON".to_string() };
    assert_eq!(format.to_string(), "the file a.json cannot be migrated: it is not JSON");
    let not_built: MigrateError = ErpError::not_built("migrate_assets", "L4").into();
    assert!(not_built.to_string().contains("lane L4"));
    let db: MigrateError = DbError::Busy.into();
    assert_eq!(db, MigrateError::Db(DbError::Busy));
    let boxed: Box<dyn std::error::Error> = Box::new(db);
    assert!(boxed.to_string().contains("in use"));
}

#[test]
fn an_empty_report_is_the_default_and_the_counts_say_their_sentence() {
    assert_eq!(MigrationReport::default(), MigrationReport { migrated: 0, skipped: Vec::new(), ..MigrationReport::default() });
    assert!(!MigrationReport::default().ran);
    assert_eq!(KindCounts::default().sentence(), "no records");
    assert_eq!(KindCounts { assets: 1, categories: 1, ..KindCounts::default() }.sentence(), "1 asset, 1 category");
    assert_eq!(KindCounts { assets: 1, categories: 1, ..KindCounts::default() }.total(), 2);
}
