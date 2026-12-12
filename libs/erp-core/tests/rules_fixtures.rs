//! The rule tests that need neither the database (lane L1) nor the ledger (lane L3a): the
//! fixtures as data, and the global invariants of design section 10.1 over the rows of the fake
//! company. The scenes that carry the fixtures are tried in `rules_scenes.rs`.
//!
//! The tests with a name from the table of section 10.1 (`gl_posted_entries_balance`,
//! `gl_trial_balance_is_zero`, `gl_balance_sheet_equation`, `inv_stock_equals_movements`) check
//! the fixture itself; the posting tests that need the ledger are the stubs of `azlin-erp-glue`'s
//! `tests/rules_*.rs`. `rules_db.rs` runs the same files through the database once it is built.
//!
//! lane L5: owns this file.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{fixture, fixture_text, int, invariants, posted_lines, rows, text, with_overlay, Row};
use serde_json::{json, Value};

const FILES: [&str; 4] = ["empty_company", "mustermann", "scenario_bad_drafts", "scenario_valid_drafts"];

/// The README promises files under 300 KB: a scene embeds the tables it shows.
const MOST_BYTES: usize = 300_000;

// ---------------------------------------------------------------- the files as data

#[test]
fn fixtures_parse_as_table_maps_and_stay_small() {
    for name in FILES {
        let file = fixture_text(name);
        assert!(file.len() < MOST_BYTES, "{name}.json has {} bytes, the README says under {MOST_BYTES}", file.len());
        let tables = fixture(name);
        assert!(!tables.is_empty(), "{name}.json has no table");
        for (table, table_rows) in &tables {
            assert!(!table_rows.is_empty(), "{name}.json: the table {table} has no row (an empty table is left out)");
        }
    }
}

#[test]
fn fixture_rows_write_every_column_and_no_tenant_id() {
    for name in FILES {
        for (table, table_rows) in &fixture(name) {
            let first: BTreeSet<&String> = table_rows[0].keys().collect();
            assert!(!table_rows[0].contains_key("tenant_id"), "{name}.json: {table} has a tenant_id column");
            for (n, row) in table_rows.iter().enumerate() {
                let keys: BTreeSet<&String> = row.keys().collect();
                assert_eq!(keys, first, "{name}.json: row {n} of {table} has other columns than row 0");
            }
        }
    }
}

#[test]
fn fixture_rows_are_unique_in_each_table() {
    for name in FILES {
        for (table, table_rows) in &fixture(name) {
            let mut whole = BTreeSet::new();
            let mut ids = BTreeSet::new();
            for row in table_rows {
                assert!(whole.insert(Value::Object(row.clone()).to_string()), "{name}.json: {table} has a row twice");
                if let Some(id) = text(row, "id") {
                    assert!(ids.insert(id.to_string()), "{name}.json: {table} has the id {id} twice");
                }
            }
        }
    }
}

#[test]
fn mustermann_holds_the_empty_company() {
    let empty = fixture("empty_company");
    let company = fixture("mustermann");
    // What the company changes of the set-up: the people, and the counters of the number sequences.
    let grows = ["employees", "number_sequences", "user_preferences", "users"];
    for (table, empty_rows) in &empty {
        let company_rows = rows(&company, table);
        assert!(!company_rows.is_empty(), "mustermann.json lacks the table {table} of the empty company");
        if grows.contains(&table.as_str()) {
            assert!(company_rows.len() >= empty_rows.len(), "mustermann.json has fewer rows of {table}");
        } else {
            assert_eq!(company_rows, empty_rows.as_slice(), "mustermann.json changes the table {table} of the empty company");
        }
    }
}

#[test]
fn the_overlays_add_new_rows_to_the_company() {
    let company = fixture("mustermann");
    for (name, entries, expected_status) in [("scenario_bad_drafts", 4, "DRAFT"), ("scenario_valid_drafts", 3, "DRAFT")] {
        let overlay = fixture(name);
        let drafts: Vec<&Row> = rows(&overlay, "journal_entries").iter().collect();
        assert_eq!(drafts.len(), entries, "{name}.json holds {entries} entries");
        assert!(drafts.iter().all(|e| text(e, "status") == Some(expected_status)), "{name}.json: every entry is a {expected_status}");
        for (table, new_rows) in &overlay {
            let old: BTreeSet<&str> = rows(&company, table).iter().filter_map(|r| text(r, "id")).collect();
            for row in new_rows {
                let id = text(row, "id").unwrap_or("?");
                assert!(!old.contains(id), "{name}.json: the id {id} of {table} is in mustermann.json already");
            }
        }
        let entry_ids: BTreeSet<&str> = drafts.iter().filter_map(|e| text(e, "id")).collect();
        let accounts: BTreeSet<&str> = rows(&company, "chart_of_accounts").iter().filter_map(|r| text(r, "id")).collect();
        for line in rows(&overlay, "journal_lines") {
            assert!(entry_ids.contains(text(line, "journal_entry_id").unwrap_or("?")), "{name}.json: a line of no entry of the file");
            assert!(accounts.contains(text(line, "account_id").unwrap_or("?")), "{name}.json: a line on an account that is not in the chart");
        }
        let books = with_overlay(&company, &overlay);
        assert_eq!(invariants(&books), Vec::<String>::new(), "{name}.json on top of mustermann.json: drafts leave the books right");
    }
}

#[test]
fn the_bad_drafts_are_bad_in_the_four_ways_the_readme_names() {
    let overlay = fixture("scenario_bad_drafts");
    let company = fixture("mustermann");
    let inactive_accounts: BTreeSet<&str> =
        rows(&company, "chart_of_accounts").iter().filter(|a| int(a, "is_active") == Some(0)).filter_map(|a| text(a, "id")).collect();
    let mut debit: BTreeMap<&str, i64> = BTreeMap::new();
    let mut credit: BTreeMap<&str, i64> = BTreeMap::new();
    let (mut both, mut negative, mut inactive): (BTreeSet<&str>, BTreeSet<&str>, BTreeSet<&str>) = Default::default();
    for line in rows(&overlay, "journal_lines") {
        let (d, c) = (int(line, "debit").unwrap_or(0), int(line, "credit").unwrap_or(0));
        let entry = text(line, "journal_entry_id").unwrap_or("?");
        *debit.entry(entry).or_default() += d;
        *credit.entry(entry).or_default() += c;
        if d > 0 && c > 0 {
            both.insert(entry);
        }
        if d < 0 || c < 0 {
            negative.insert(entry);
        }
        if inactive_accounts.contains(text(line, "account_id").unwrap_or("?")) {
            inactive.insert(entry);
        }
    }
    let unbalanced = debit.iter().filter(|&(entry, d)| credit.get(entry) != Some(d)).count();
    assert_eq!(
        (unbalanced, both.len(), negative.len(), inactive.len()),
        (1, 1, 1, 1),
        "the entries that are unbalanced, have a line on both sides, a negative amount, a line on an inactive account"
    );
    let bad: BTreeSet<&str> = both.iter().chain(&negative).chain(&inactive).copied().collect();
    assert_eq!(bad.len(), 3, "the three defects of lines are in three entries, the fourth entry is the unbalanced one");
}

// ---------------------------------------------------------------- invented data

/// Words of a text, cut at spaces and at the marks around an address.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || ",;()<>\"'".contains(c)).filter(|w| !w.is_empty())
}

fn strings<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(s) => out.push(s),
        Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
        Value::Object(map) => map.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// Two letters, two digits, then letters and digits: the shape of an IBAN.
fn looks_like_an_iban(word: &str) -> bool {
    let bytes = word.as_bytes();
    (15..=34).contains(&bytes.len())
        && bytes[0].is_ascii_uppercase()
        && bytes[1].is_ascii_uppercase()
        && bytes[2].is_ascii_digit()
        && bytes[3].is_ascii_digit()
        && bytes[4..].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

#[test]
fn fixtures_are_invented() {
    for name in FILES {
        let tables = fixture(name);
        let mut all = Vec::new();
        let value = serde_json::to_value(&tables).expect("tables are JSON");
        strings(&value, &mut all);
        for one in all {
            for word in words(one) {
                if word.contains('@') {
                    assert!(word.trim_end_matches('.').ends_with("example.test"), "{name}.json: the address {word} is not at example.test");
                }
                if looks_like_an_iban(word) {
                    assert_eq!(&word[2..4], "00", "{name}.json: {word} has IBAN check digits other than 00, so it could be real");
                }
                let link = word.starts_with("http://") || word.starts_with("https://");
                assert!(!link || word.contains("example.test"), "{name}.json: the link {word} is not at example.test");
            }
        }
    }
}

#[test]
fn fixture_users_have_no_password() {
    for name in ["empty_company", "mustermann"] {
        let tables = fixture(name);
        let users = rows(&tables, "users");
        assert!(!users.is_empty(), "{name}.json has no user");
        for user in users {
            assert_eq!(text(user, "password_hash"), Some("unset"), "{name}.json: a user has something in the place of a password hash");
            assert!(text(user, "email").is_some_and(|e| e.ends_with("@example.test")), "{name}.json: a user is not at example.test");
        }
    }
}

// ---------------------------------------------------------------- the permission keys and the roles

/// The permission keys of the app's index: `data/ui/api_index.json` has one entry for each endpoint, with its `permissions`.
fn index_keys() -> BTreeSet<String> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/ui/api_index.json");
    let index: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("the index of the endpoints")).expect("the index is JSON");
    let entries = index.as_object().expect("the index is an object");
    entries
        .values()
        .flat_map(|entry| entry["permissions"].as_array().expect("an entry names its permissions").iter())
        .map(|key| key.as_str().expect("a permission is a text").to_string())
        .collect()
}

/// Who holds a key: the seed rule of the roles, written out once more. The app's own is `seed_permissions` in
/// `azul-erp/src/auth.rs`. The e2e scenarios `erp_role_menu_*` try both: the accountant's menu comes from the rows of the fixture, the
/// warehouse's from the app's rule, and both show the groups and the pages the app's report names.
fn seed_rule(role: &str, key: &str) -> bool {
    let reading = key.ends_with(":read") || key.ends_with(":read_own");
    let any = |prefixes: &[&str]| prefixes.iter().any(|p| key.starts_with(p));
    role == "administrator"
        || key.starts_with("self:")
        || match role {
            "viewer" => reading,
            "accountant" => any(&["accounting:", "ar:", "ap:", "banking:", "assets:", "billing:"]),
            "sales" => any(&["sales:", "crm:", "returns:", "ecommerce:"]) || (key.starts_with("ar:") && reading),
            "purchasing" => any(&["procurement:", "ap:", "inventory:"]),
            "warehouse" => any(&["inventory:", "logistics:", "returns:"]),
            _ => false,
        }
}

#[test]
fn the_permission_list_is_the_permissions_of_the_index() {
    let text = fixture_text("permission_keys");
    let listed: BTreeSet<String> = serde_json::from_str::<Value>(&text).expect("a JSON list")["keys"]
        .as_array()
        .expect("the keys")
        .iter()
        .map(|k| k.as_str().expect("a key is a text").to_string())
        .collect();
    let held = index_keys();
    assert_eq!(listed, held, "fixtures/permission_keys.json is not the permissions of data/ui/api_index.json: run `scripts/azerp_fixtures.py --keys-from-index`");
    assert_eq!(held.len(), 240, "the keys of the old API files (224) and the 16 `sales:` keys the app derives");
    for key in ["self:read", "sales:invoice:read", "sales:quote:create", "assets:asset:read"] {
        assert!(held.contains(key), "{key} is not in the index");
    }
}

#[test]
fn the_roles_hold_what_the_seed_rule_gives_them() {
    let keys = index_keys();
    let tables = fixture("mustermann");
    let mut sizes = BTreeMap::new();
    for role in ["administrator", "accountant", "sales", "purchasing", "warehouse", "viewer"] {
        let held: BTreeSet<String> = rows(&tables, "role_permissions")
            .iter()
            .filter(|row| text(row, "role_id") == Some(role))
            .map(|row| text(row, "permission_key").expect("a permission key").to_string())
            .collect();
        let rule: BTreeSet<String> = keys.iter().filter(|key| seed_rule(role, key)).cloned().collect();
        assert_eq!(held, rule, "the rows of {role} are not what the seed rule gives");
        sizes.insert(role, held.len());
    }
    assert_eq!(
        sizes,
        BTreeMap::from([("accountant", 63), ("administrator", 240), ("purchasing", 34), ("sales", 43), ("viewer", 91), ("warehouse", 27)])
    );
    assert_eq!(rows(&tables, "role_permissions").len(), 498);
    for row in rows(&tables, "role_permissions") {
        assert!(keys.contains(text(row, "permission_key").expect("a key")), "a role holds a key that is not in the index");
    }
}

// ---------------------------------------------------------------- the tests of design 10.1 that the fixture answers

/// 10.1 `gl_posted_entries_balance`: on the fixture, every POSTED `journal_entries` row has
/// SUM(debit) = SUM(credit). The company has 24 posted entries and the empty company none.
#[test]
fn gl_posted_entries_balance() {
    let company = fixture("mustermann");
    assert_eq!(common::posted_entries(&company).len(), 24, "the posted entries of mustermann.json");
    assert_eq!(common::unbalanced_entries(&company), Vec::<String>::new());
    assert_eq!(common::unbalanced_entries(&fixture("empty_company")), Vec::<String>::new());
}

/// 10.1 `gl_trial_balance_is_zero`: SUM(debit) - SUM(credit) over all posted lines is 0, and so is
/// it for each fiscal year of the fixture.
#[test]
fn gl_trial_balance_is_zero() {
    let company = fixture("mustermann");
    assert_eq!(common::trial_balance_total(&company), 0);
    let years: BTreeMap<&str, &str> = rows(&company, "journal_entries")
        .iter()
        .filter(|e| text(e, "status") == Some("POSTED"))
        .filter_map(|e| Some((text(e, "id")?, text(e, "fiscal_year_id")?)))
        .collect();
    let mut by_year: BTreeMap<&str, i64> = BTreeMap::new();
    for line in posted_lines(&company) {
        let year = years.get(text(line, "journal_entry_id").unwrap_or("?")).copied().unwrap_or("none");
        *by_year.entry(year).or_default() += int(line, "debit").unwrap_or(0) - int(line, "credit").unwrap_or(0);
    }
    assert_eq!(by_year.keys().copied().collect::<Vec<_>>(), ["fy-2025", "fy-2026"], "the fiscal years that have postings");
    assert!(by_year.values().all(|total| *total == 0), "the trial balance of a fiscal year is not zero: {by_year:?}");
}

/// 10.1 `gl_balance_sheet_equation`: Assets = Liabilities + Equity + (Revenue - Expense). Debits
/// less credits per account type, over the posted lines; every posted line is on an account of the
/// chart and the account has one of the five types.
#[test]
fn gl_balance_sheet_equation() {
    let company = fixture("mustermann");
    let types: BTreeMap<&str, &str> = rows(&company, "chart_of_accounts")
        .iter()
        .filter_map(|a| Some((text(a, "id")?, text(a, "type")?)))
        .collect();
    let mut net: BTreeMap<&str, i64> = BTreeMap::new();
    for line in posted_lines(&company) {
        let account = text(line, "account_id").unwrap_or("?");
        let kind = types.get(account).copied().unwrap_or_else(|| panic!("a posted line is on the account {account}, which is not in the chart"));
        *net.entry(kind).or_default() += int(line, "debit").unwrap_or(0) - int(line, "credit").unwrap_or(0);
    }
    let kinds: Vec<&str> = net.keys().copied().collect();
    assert_eq!(kinds, ["ASSET", "EQUITY", "EXPENSE", "LIABILITY", "REVENUE"], "the account types with postings");
    let assets = net["ASSET"];
    let liabilities = -net["LIABILITY"];
    let equity = -net["EQUITY"];
    let revenue = -net["REVENUE"];
    let expense = net["EXPENSE"];
    assert_eq!(assets, liabilities + equity + (revenue - expense), "assets {assets}, liabilities {liabilities}, equity {equity}, revenue {revenue}, expense {expense}");
}

/// 10.1 `inv_stock_equals_movements` (G3): `stock_levels.quantity_on_hand` equals the signed sum of
/// `stock_movements` per product and warehouse. Every scenario test of the ledger ends with
/// [`common::invariants`] on the dump, which holds this too.
#[test]
fn inv_stock_equals_movements() {
    let company = fixture("mustermann");
    assert_eq!(common::stock_differences(&company), Vec::<String>::new());
    assert!(!rows(&company, "stock_levels").is_empty() && !rows(&company, "stock_movements").is_empty());
}

// ---------------------------------------------------------------- the checks check

#[test]
fn the_invariants_notice_a_broken_book() {
    let company = fixture("mustermann");
    assert_eq!(invariants(&company), Vec::<String>::new());

    let mut unbalanced = company.clone();
    let line = unbalanced.get_mut("journal_lines").and_then(|l| l.first_mut()).expect("a line");
    let debit = int(line, "debit").unwrap_or(0) + 1;
    line.insert("debit".to_string(), json!(debit));
    let found = invariants(&unbalanced);
    assert!(found.iter().any(|f| f.starts_with("G1")), "G1 not noticed: {found:?}");
    assert!(found.iter().any(|f| f.starts_with("G2")), "G2 not noticed: {found:?}");

    let mut stock = company;
    let level = stock.get_mut("stock_levels").and_then(|l| l.first_mut()).expect("a level");
    level.insert("quantity_on_hand".to_string(), json!(12345.0));
    assert!(invariants(&stock).iter().any(|f| f.starts_with("G3")), "G3 not noticed");
}
