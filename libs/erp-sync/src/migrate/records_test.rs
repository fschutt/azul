use super::*;

use serde_json::json;

/// A record file of `kind` with the header the app writes in front of the fields.
fn file(kind: Kind, id: &str, fields: Value) -> (String, Vec<u8>) {
    let mut body = fields;
    body["format"] = json!(kind.format());
    body["version"] = json!(1);
    body["id"] = json!(id);
    (format!("erp/{}/{id}.json", kind.folder()), serde_json::to_vec_pretty(&body).unwrap_or_default())
}

fn asset(id: &str, number: &str) -> (String, Vec<u8>) {
    file(
        Kind::Asset,
        id,
        json!({
            "asset_number": number, "name": "Laptop", "acquisition_date": "2026-01-15", "acquisition_cost": "1596.64",
            "useful_life_years": 3
        }),
    )
}

fn why(records: &Records, key: &str) -> String {
    records.skipped.iter().find(|(file, _)| file == key).map(|(_, why)| why.clone()).unwrap_or_default()
}

#[test]
fn a_key_is_a_record_when_it_names_a_known_folder_and_a_plain_id() {
    for kind in Kind::ALL {
        let key = format!("erp/{}/x-1_A.json", kind.folder());
        assert_eq!(parse_key(&key), Some((kind, "x-1_A".to_string())), "{key}");
    }
    for other in [
        "erp/settings.json",
        "erp/exports/assets.csv",
        "erp/exports/x.json",
        "erp/assets/x.txt",
        "erp/assets/sub/x.json",
        "erp/assets/.json",
        "erp/assets/a b.json",
        "erp/assets/../x.json",
        "erp/invoices/x.json",
        "notes/assets/x.json",
        "erp/assets/",
        "erp/changes/dev-1/000000000001.json",
        "erp/migrated-to-db.json",
    ] {
        assert_eq!(parse_key(other), None, "{other}");
    }
}

#[test]
fn the_kinds_are_in_the_order_their_tables_are_written_and_say_their_nouns() {
    assert_eq!(Kind::ALL.iter().map(|k| k.table()).collect::<Vec<_>>(), [
        "asset_categories",
        "asset_locations",
        "fixed_assets",
        "maintenance_logs",
        "asset_checkouts"
    ]);
    assert!(Kind::ALL.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(Kind::Maintenance.noun(1), "maintenance entry");
    assert_eq!(Kind::Maintenance.noun(2), "maintenance entries");
    assert_eq!(Kind::Category.noun(1), "category");
    assert_eq!(Kind::Checkout.noun(0), "check-outs");
}

#[test]
fn an_asset_file_becomes_a_row_of_the_registry_columns() {
    let (key, bytes) = file(
        Kind::Asset,
        "a1",
        json!({
            "asset_number": "A-0042", "name": "ThinkPad \"Carbon\"", "category_id": "c1", "location_id": "l1",
            "serial_number": "PF-2XK91", "acquisition_date": "2026-1-5", "acquisition_cost": "1596.64",
            "residual_value": "100", "useful_life_years": 3, "depreciation_method": "DECLINING_BALANCE",
            "declining_rate_bp": 2500, "status": "CHECKED_OUT", "custodian": "Ada", "maintenance_interval_months": 12,
            "disposal_date": "2028-06-30", "disposal_amount": "250.5", "notes": "Line one\nline two", "colour": "red"
        }),
    );
    let (c1, c2) = (file(Kind::Category, "c1", json!({"name": "IT"})), file(Kind::Location, "l1", json!({"name": "Office"})));
    let records = read_files(&[(key, bytes), c1, c2]);
    assert!(records.skipped.is_empty(), "{:?}", records.skipped);
    let row = &records.of(Kind::Asset)[0].row;
    assert_eq!(row["asset_number"], "A-0042");
    assert_eq!(row["name"], "ThinkPad \"Carbon\"");
    assert_eq!(row["acquisition_date"], "2026-01-05", "a day is written with two digits");
    assert_eq!(row["acquisition_cost"], 159_664);
    assert_eq!(row["residual_value"], 10_000);
    assert_eq!(row["book_value"], 159_664, "nothing is depreciated in the books yet");
    assert_eq!(row["accumulated_depreciation"], 0);
    assert_eq!(row["disposal_amount"], 25_050);
    assert_eq!(row["disposal_date"], "2028-06-30");
    assert_eq!(row["status"], "CHECKED_OUT");
    assert_eq!(row["depreciation_method"], "DECLINING_BALANCE");
    assert_eq!(row["declining_rate_bp"], 2500);
    assert_eq!(row["category_id"], "c1");
    assert!(!row.contains_key("colour"), "a field this version does not know is left out");
}

#[test]
fn what_a_file_leaves_out_takes_its_default_and_an_empty_text_is_nothing() {
    let minimal = file(
        Kind::Asset,
        "a1",
        json!({"asset_number": "A-1", "name": "Desk", "acquisition_date": "2025-03-01", "acquisition_cost": "450", "useful_life_years": 10,
               "serial_number": "", "custodian": "", "category_id": ""}),
    );
    let records = read_files(&[minimal]);
    let row = &records.of(Kind::Asset)[0].row;
    assert_eq!(row["status"], "IN_USE");
    assert_eq!(row["depreciation_method"], "STRAIGHT_LINE");
    assert_eq!(row["residual_value"], 0);
    assert_eq!(row["acquisition_cost"], 45_000);
    for column in ["serial_number", "custodian", "category_id", "location_id", "notes", "disposal_date", "disposal_amount"] {
        assert!(row[column].is_null(), "{column}");
    }
    assert_eq!(row["declining_rate_bp"], 0);
    assert_eq!(row["maintenance_interval_months"], 0);
}

#[test]
fn a_disposal_without_an_amount_is_a_disposal_for_nothing() {
    let sold = file(
        Kind::Asset,
        "a1",
        json!({"asset_number": "A-1", "name": "Desk", "acquisition_date": "2025-03-01", "acquisition_cost": "450", "useful_life_years": 10,
               "disposal_date": "2026-01-01"}),
    );
    let records = read_files(&[sold]);
    let row = &records.of(Kind::Asset)[0].row;
    assert_eq!(row["disposal_date"], "2026-01-01");
    assert_eq!(row["disposal_amount"], 0);
}

#[test]
fn a_file_that_cannot_be_read_is_skipped_with_its_reason() {
    let good = asset("a1", "A-1");
    let (_, misnamed) = asset("a2", "A-2");
    let newer = String::from_utf8(asset("a3", "A-3").1).unwrap_or_default().replace("\"version\": 1", "\"version\": 9");
    let float = String::from_utf8(asset("a4", "A-4").1).unwrap_or_default().replace("\"1596.64\"", "1596.64");
    let bad_day = String::from_utf8(asset("a5", "A-5").1).unwrap_or_default().replace("2026-01-15", "2026-02-30");
    let status = String::from_utf8(asset("a6", "A-6").1).unwrap_or_default().replace("\"useful_life_years\": 3", "\"useful_life_years\": 3, \"status\": \"LOST\"");
    let wrong_kind = file(Kind::Category, "a7", json!({"name": "x"}));
    let records = read_files(&[
        good,
        ("erp/assets/someone-else.json".to_string(), misnamed),
        ("erp/assets/a3.json".to_string(), newer.into_bytes()),
        ("erp/assets/a4.json".to_string(), float.into_bytes()),
        ("erp/assets/a5.json".to_string(), bad_day.into_bytes()),
        ("erp/assets/a6.json".to_string(), status.into_bytes()),
        ("erp/assets/broken.json".to_string(), b"{ nope".to_vec()),
        ("erp/assets/a7.json".to_string(), wrong_kind.1),
        ("erp/settings.json".to_string(), b"{\"theme\":\"flat\"}".to_vec()),
        ("erp/exports/assets.csv".to_string(), b"a,b\n".to_vec()),
    ]);
    assert_eq!(records.of(Kind::Asset).len(), 1, "only the good file is read");
    assert!(why(&records, "erp/assets/someone-else.json").contains("id is not its file"), "{records:?}");
    assert!(why(&records, "erp/assets/a3.json").contains("newer AzERP (version 9)"));
    assert!(why(&records, "erp/assets/a4.json").contains("a field is wrong"), "a float is not money");
    assert!(why(&records, "erp/assets/a5.json").contains("2026-02-30"));
    assert!(why(&records, "erp/assets/a6.json").contains("status"));
    assert!(why(&records, "erp/assets/broken.json").contains("not a JSON file"));
    assert!(why(&records, "erp/assets/a7.json").contains("of this kind"));
    assert_eq!(records.skipped.len(), 7, "the settings and the CSV are not records and are not reported: {:?}", records.skipped);
}

#[test]
fn an_asset_number_is_used_once_and_the_first_file_keeps_it() {
    let records = read_files(&[asset("b2", "A-1"), asset("a1", "A-1"), asset("c3", "A-2")]);
    let ids: Vec<&str> = records.of(Kind::Asset).iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["a1", "c3"]);
    assert_eq!(why(&records, "erp/assets/b2.json"), "the number A-1 is the number of erp/assets/a1.json already");
}

#[test]
fn a_log_entry_of_an_asset_that_is_not_there_is_skipped_and_a_missing_category_is_dropped_with_a_note() {
    let (key, bytes) = file(
        Kind::Asset,
        "a1",
        json!({"asset_number": "A-1", "name": "Desk", "acquisition_date": "2025-03-01", "acquisition_cost": "450", "useful_life_years": 10,
               "category_id": "gone", "location_id": "l1"}),
    );
    let place = file(Kind::Location, "l1", json!({"name": "Office"}));
    let entry = file(Kind::Maintenance, "m1", json!({"asset_id": "a1", "date": "2026-03-01", "description": "Oil"}));
    let lost_entry = file(Kind::Maintenance, "m2", json!({"asset_id": "nobody", "date": "2026-03-01"}));
    let lost_checkout = file(Kind::Checkout, "k1", json!({"asset_id": "nobody", "custodian": "Ada", "checked_out": "2026-02-01"}));
    let records = read_files(&[(key, bytes), place, entry, lost_entry, lost_checkout]);
    let row = &records.of(Kind::Asset)[0].row;
    assert!(row["category_id"].is_null());
    assert_eq!(row["location_id"], "l1");
    assert_eq!(records.notes, ["erp/assets/a1.json: the category gone is not there; the asset has none"]);
    assert_eq!(records.of(Kind::Maintenance).len(), 1);
    assert!(records.of(Kind::Checkout).is_empty());
    assert_eq!(records.skipped.len(), 2);
    assert!(why(&records, "erp/maintenance/m2.json").contains("its asset nobody is not among the records"));
    assert_eq!(records.total(), 3);
}

#[test]
fn money_and_days_follow_the_rules_of_the_files() {
    assert_eq!(amount("1596.64"), Ok(159_664));
    assert_eq!(amount("-0.50"), Ok(-50));
    assert_eq!(amount("12"), Ok(1200));
    assert_eq!(amount("12.5"), Ok(1250));
    assert_eq!(amount(" 7.05 "), Ok(705));
    for bad in ["", "1,5", "1.234", "-", ".5", "1e3", "abc", "92233720368547759"] {
        assert!(amount(bad).is_err(), "{bad}");
    }
    assert_eq!(day("2026-01-15"), Ok("2026-01-15".to_string()));
    assert_eq!(day("2024-02-29"), Ok("2024-02-29".to_string()));
    assert_eq!(day("2026-2-9"), Ok("2026-02-09".to_string()));
    for bad in ["", "2026-02-30", "2025-02-29", "2026-13-01", "2026-00-10", "2026-01-00", "15.01.2026", "26-01-15", "2026-01-15-01"] {
        assert!(day(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_text_over_the_cap_is_a_reason_not_a_crash() {
    let big = "x".repeat(MAX_TEXT_BYTES + 1);
    let note = file(Kind::Location, "l1", json!({"name": "Office", "notes": big}));
    let records = read_files(&[note]);
    assert!(records.of(Kind::Location).is_empty());
    assert!(why(&records, "erp/locations/l1.json").contains("notes is over"));
}
