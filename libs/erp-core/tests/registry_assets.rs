//! The five asset record kinds as tables: categories, locations, fixed assets, checkouts and
//! maintenance logs, through registered statements only (design section 17.2).

use azul_erp_core::{dump_tables, load_tables, DbError, ErpDb, MemDb, Registry, Val};

fn empty() -> MemDb {
    MemDb::new(Registry::embedded().expect("the shipped data loads")).expect("opens in memory")
}

fn text(value: &str) -> Val {
    Val::from(value)
}

fn run(db: &MemDb, statement: &str, args: &[(&str, Val)]) {
    if let Err(e) = db.run(statement, args) {
        panic!("{statement} failed: {e}");
    }
}

fn category(db: &MemDb, id: &str, name: &str, years: i64) {
    run(db, "asset_categories__insert", &[("id", text(id)), ("name", text(name)), ("useful_life_years", Val::Int(years))]);
}

fn location(db: &MemDb, id: &str, name: &str) {
    run(db, "asset_locations__insert", &[("id", text(id)), ("name", text(name)), ("address", text("Main street 1"))]);
}

fn asset(db: &MemDb, id: &str, number: &str, name: &str, category: Option<&str>, cost: i64) -> Result<(), DbError> {
    db.run(
        "assets_create_fixed_asset",
        &[
            ("id", text(id)),
            ("asset_number", text(number)),
            ("name", text(name)),
            ("acquisition_date", text("2026-01-15")),
            ("acquisition_cost", Val::Int(cost)),
            ("useful_life_years", Val::Int(3)),
            ("depreciation_method", text("STRAIGHT_LINE")),
            ("book_value", Val::Int(cost)),
            ("category_id", category.map_or(Val::Null, text)),
            ("location_id", text("loc-1")),
        ],
    )
    .map(|_| ())
}

fn stocked() -> MemDb {
    let db = empty();
    category(&db, "cat-1", "Laptops", 3);
    category(&db, "cat-2", "Vehicles", 6);
    location(&db, "loc-1", "Head office");
    asset(&db, "fa-1", "A-0001", "Laptop Ada", Some("cat-1"), 150_000).expect("inserts");
    asset(&db, "fa-2", "A-0002", "Laptop Grace", Some("cat-1"), 180_000).expect("inserts");
    asset(&db, "fa-3", "A-0003", "Delivery van", Some("cat-2"), 2_400_000).expect("inserts");
    db
}

fn names(rows: &azul_erp_core::Rows, column: &str) -> Vec<String> {
    (0..rows.rows.len())
        .map(|i| match rows.get(i, column) {
            Some(Val::Text(t)) => t.clone(),
            other => panic!("a text was expected in {column}, got {other:?}"),
        })
        .collect()
}

#[test]
fn the_five_kinds_are_stored_and_read_back() {
    let db = stocked();
    let row = db.run("fixed_assets__get", &[("id", text("fa-1"))]).expect("reads");
    assert_eq!(row.get(0, "name"), Some(&text("Laptop Ada")));
    assert_eq!(row.get(0, "acquisition_cost"), Some(&Val::Int(150_000)));
    assert_eq!(row.get(0, "status"), Some(&text("IN_USE")), "the default status");
    assert_eq!(row.get(0, "residual_value"), Some(&Val::Int(0)));
    assert_eq!(row.get(0, "declining_rate_bp"), Some(&Val::Int(0)));

    run(
        &db,
        "asset_checkouts__insert",
        &[
            ("id", text("co-1")),
            ("asset_id", text("fa-1")),
            ("custodian", text("Ada")),
            ("checked_out", text("2026-02-01")),
            ("due_date", text("2026-02-15")),
        ],
    );
    run(
        &db,
        "maintenance_logs__insert",
        &[
            ("id", text("ml-1")),
            ("asset_id", text("fa-3")),
            ("maintenance_date", text("2026-03-01")),
            ("description", text("Oil change")),
            ("cost", Val::Int(12_000)),
            ("kind", text("SERVICE")),
        ],
    );
    for (table, count) in [
        ("asset_categories", 2),
        ("asset_locations", 1),
        ("fixed_assets", 3),
        ("asset_checkouts", 1),
        ("maintenance_logs", 1),
    ] {
        let total = db.run(&format!("{table}__count"), &[]).expect("counts");
        assert_eq!(total.get(0, "total"), Some(&Val::Int(count)), "{table}");
    }
    let log = db.run("maintenance_logs__get", &[("id", text("ml-1"))]).expect("reads");
    assert_eq!(log.get(0, "cost"), Some(&Val::Int(12_000)));
    db.integrity_check().expect("whole");
}

#[test]
fn the_asset_list_is_filtered_sorted_and_paged() {
    let db = stocked();
    let list = |args: &[(&str, Val)]| db.run("assets_list_fixed_assets_paginated", args).expect("lists");

    let all = list(&[]);
    assert_eq!(names(&all, "asset_number"), ["A-0001", "A-0002", "A-0003"]);
    assert_eq!(all.get(0, "category_name"), Some(&text("Laptops")));
    assert_eq!(all.get(0, "location_name"), Some(&text("Head office")));

    assert_eq!(names(&list(&[("q", text("laptop"))]), "asset_number"), ["A-0001", "A-0002"], "q matches the name");
    assert_eq!(names(&list(&[("q", text("A-0003"))]), "name"), ["Delivery van"], "q matches the number");
    assert_eq!(names(&list(&[("category_id", text("cat-2"))]), "name"), ["Delivery van"]);
    assert_eq!(list(&[("status", text("DISPOSED"))]).rows.len(), 0);
    assert_eq!(list(&[("q", text("laptop")), ("category_id", text("cat-2"))]).rows.len(), 0, "the filters join with AND");
    assert_eq!(names(&list(&[("limit", Val::Int(1)), ("offset", Val::Int(1))]), "asset_number"), ["A-0002"]);
    assert_eq!(list(&[("q", text(""))]).rows.len(), 3, "an empty search filters nothing");
}

#[test]
fn the_generated_list_filters_by_any_column_and_sorts_by_a_whitelisted_one() {
    let db = stocked();
    let by_category = db.run("fixed_assets__list", &[("category_id", text("cat-1"))]).expect("lists");
    assert_eq!(by_category.rows.len(), 2);
    let sorted = db.run("fixed_assets__list", &[("sort_by", text("acquisition_cost")), ("sort_order", text("DESC"))]).expect("lists");
    assert_eq!(names(&sorted, "asset_number"), ["A-0003", "A-0002", "A-0001"]);
    let searched = db.run("fixed_assets__list", &[("q", text("van"))]).expect("lists");
    assert_eq!(names(&searched, "asset_number"), ["A-0003"]);
    match db.run("fixed_assets__list", &[("sort_by", text("name; DROP TABLE fixed_assets"))]) {
        Err(DbError::BadArgument { param, .. }) => assert_eq!(param, "sort_by"),
        other => panic!("a column that is not on the list was expected to be refused, got {other:?}"),
    }
    assert_eq!(db.run("fixed_assets__count", &[]).expect("counts").get(0, "total"), Some(&Val::Int(3)), "the table is still there");
}

#[test]
fn an_asset_number_is_used_once_and_a_category_must_exist() {
    let db = stocked();
    let twice = asset(&db, "fa-9", "A-0001", "Another", Some("cat-1"), 1);
    assert!(matches!(twice, Err(DbError::Constraint(_))), "{twice:?}");
    let nowhere = asset(&db, "fa-9", "A-0009", "Another", Some("cat-none"), 1);
    assert!(matches!(nowhere, Err(DbError::Constraint(_))), "{nowhere:?}");
    asset(&db, "fa-9", "A-0009", "No category", None, 1).expect("a category is optional");
    let missing = db.run("asset_checkouts__insert", &[
        ("id", text("co-9")),
        ("asset_id", text("fa-none")),
        ("custodian", text("Ada")),
        ("checked_out", text("2026-02-01")),
    ]);
    assert!(matches!(missing, Err(DbError::Constraint(_))), "a checkout of an asset that is not there: {missing:?}");
}

#[test]
fn a_category_in_use_cannot_be_deleted_and_an_unused_one_can() {
    let db = stocked();
    let in_use = db.run("asset_categories__delete", &[("id", text("cat-1"))]);
    assert!(matches!(in_use, Err(DbError::Constraint(_))), "{in_use:?}");
    category(&db, "cat-3", "Furniture", 10);
    run(&db, "asset_categories__delete", &[("id", text("cat-3"))]);
    assert_eq!(db.run("asset_categories__count", &[]).expect("counts").get(0, "total"), Some(&Val::Int(2)));
}

#[test]
fn a_checkout_runs_from_check_out_to_check_in() {
    let db = stocked();
    run(&db, "asset_checkouts__insert", &[
        ("id", text("co-1")),
        ("asset_id", text("fa-1")),
        ("custodian", text("Ada")),
        ("checked_out", text("2026-02-01")),
    ]);
    run(&db, "fixed_assets__update", &[("id", text("fa-1")), ("status", text("CHECKED_OUT")), ("custodian", text("Ada"))]);
    let out = db.run("fixed_assets__get", &[("id", text("fa-1"))]).expect("reads");
    assert_eq!(out.get(0, "status"), Some(&text("CHECKED_OUT")));
    assert_eq!(out.get(0, "custodian"), Some(&text("Ada")));
    assert_eq!(out.get(0, "name"), Some(&text("Laptop Ada")), "a column that was not given is not changed");

    run(&db, "asset_checkouts__update", &[("id", text("co-1")), ("checked_in", text("2026-02-10"))]);
    run(&db, "fixed_assets__update", &[("id", text("fa-1")), ("status", text("IN_USE")), ("custodian", Val::Null)]);
    let back = db.run("fixed_assets__get", &[("id", text("fa-1"))]).expect("reads");
    assert_eq!(back.get(0, "custodian"), Some(&Val::Null), "a column that was given as null is set to null");
    let checkout = db.run("asset_checkouts__get", &[("id", text("co-1"))]).expect("reads");
    assert_eq!(checkout.get(0, "checked_in"), Some(&text("2026-02-10")));
    assert_eq!(checkout.get(0, "due_date"), Some(&Val::Null));
}

#[test]
fn depreciation_lowers_the_book_value_and_a_disposed_asset_is_left_out() {
    let db = stocked();
    let preview = db.run("assets_get_assets_for_depreciation_preview", &[]).expect("reads");
    assert_eq!(preview.rows.len(), 3);
    run(&db, "assets_update_asset_values_after_depreciation", &[("id", text("fa-1")), ("depreciation_amount", Val::Int(50_000))]);
    let row = db.run("fixed_assets__get", &[("id", text("fa-1"))]).expect("reads");
    assert_eq!(row.get(0, "book_value"), Some(&Val::Int(100_000)));
    assert_eq!(row.get(0, "accumulated_depreciation"), Some(&Val::Int(50_000)));
    run(&db, "fixed_assets__update", &[("id", text("fa-2")), ("status", text("DISPOSED"))]);
    run(&db, "fixed_assets__update", &[("id", text("fa-3")), ("book_value", Val::Int(0))]);
    let preview = db.run("assets_get_assets_for_depreciation_preview", &[]).expect("reads");
    assert_eq!(names(&preview, "id"), ["fa-1"], "a disposed asset and a fully depreciated asset are left out");
}

#[test]
fn the_asset_tables_dump_to_json_and_load_into_another_database() {
    let db = stocked();
    run(&db, "asset_checkouts__insert", &[
        ("id", text("co-1")),
        ("asset_id", text("fa-1")),
        ("custodian", text("Ada")),
        ("checked_out", text("2026-02-01")),
    ]);
    let dump = dump_tables(&db).expect("dumps");
    assert_eq!(dump.get("fixed_assets").map(Vec::len), Some(3));
    assert_eq!(dump.get("asset_categories").map(Vec::len), Some(2));
    assert_eq!(dump.get("asset_checkouts").map(Vec::len), Some(1));
    assert!(!dump.contains_key("journal_entries"), "a table with no row is left out");
    let json = serde_json::to_string(&dump).expect("is JSON");
    let again: azul_erp_core::TableMap = serde_json::from_str(&json).expect("reads the JSON back");
    let other = empty();
    load_tables(&other, &again).expect("loads");
    assert_eq!(dump_tables(&other).expect("dumps again"), dump, "the round trip changes nothing");
    other.integrity_check().expect("whole");
}
