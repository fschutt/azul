//! The view model: a view's field in a record, the cells by column type, the arguments a list
//! sends (only those the statement declares), the source of a view. No window, no turso: a stub
//! database that records what it was asked.

use std::sync::Mutex;

use azul_erp_core::{
    ColType, DbError, ErpDb, GenericRecord, ListQuery, ParamDef, Registry, Rows, Statement, StmtKind, Touched, Tx, Val,
};

use super::{cell, count, grid, list, source, table_of, Source, PAGE_ROWS};
use crate::{
    catalog::Catalog,
    views::{
        rows::{Ctx, Value, ViewRecord},
        spec::{ColumnSpec, ColumnType},
    },
};

fn record(row: Vec<(&str, Val)>) -> GenericRecord {
    GenericRecord { table: "sales_companies".to_string(), row: row.into_iter().map(|(c, v)| (c.to_string(), v)).collect() }
}

/// Row `at` of `rows` as a record.
fn of_row(rows: &Rows, at: usize) -> GenericRecord {
    GenericRecord {
        table: "companies".to_string(),
        row: rows.columns.iter().cloned().zip(rows.rows[at].iter().cloned()).collect(),
    }
}

fn column(field: &str, kind: ColumnType) -> ColumnSpec {
    ColumnSpec { field: field.to_string(), title: field.to_string(), kind, width: 100.0, sortable: true }
}

fn ctx_day() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2026, 12, 12).expect("a date")
}

/// The statements a stub was asked: the name and the arguments of each.
type Asked = Vec<(String, Vec<(String, Val)>)>;

/// A database that answers every statement with the same rows and keeps the arguments it got.
struct Stub {
    registry: Registry,
    answer: Rows,
    asked: Mutex<Asked>,
}

impl Stub {
    fn new(declared: Option<&[&str]>, answer: Rows) -> Stub {
        let statements = declared
            .map(|names| {
                vec![Statement {
                    name: "sales_list_companies".to_string(),
                    kind: StmtKind::Read,
                    table: Some("companies".to_string()),
                    sql: Vec::new(),
                    params: names
                        .iter()
                        .map(|n| ParamDef { name: (*n).to_string(), ty: ColType::Text, optional: true, default: None })
                        .collect(),
                    filters: Vec::new(),
                    order_by: Vec::new(),
                    returns: Vec::new(),
                    writes: Vec::new(),
                }]
            })
            .unwrap_or_default();
        Stub { registry: Registry::from_parts(Vec::new(), statements), answer, asked: Mutex::new(Vec::new()) }
    }

    fn args(&self) -> Vec<String> {
        let asked = self.asked.lock().expect("lock");
        asked.last().map(|(_, args)| args.iter().map(|(n, _)| n.clone()).collect()).unwrap_or_default()
    }
}

impl ErpDb for Stub {
    fn registry(&self) -> &Registry {
        &self.registry
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        self.asked
            .lock()
            .expect("lock")
            .push((statement.to_string(), args.iter().map(|(n, v)| ((*n).to_string(), v.clone())).collect()));
        Ok(self.answer.clone())
    }

    fn transaction(&self, _f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        Ok(Touched::default())
    }

    fn row_image(&self, _table: &str, _pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        Ok(None)
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        Ok(())
    }
}

fn two_rows() -> Rows {
    Rows {
        columns: vec!["id".into(), "name".into(), "supplier_name".into(), "total".into(), "due".into(), "status".into()],
        rows: vec![
            vec![
                Val::from("c-1"),
                Val::from("Acme"),
                Val::from("Bolt AG"),
                Val::Int(123_456),
                Val::from("2026-01-15 09:30:00"),
                Val::from("IN_USE"),
            ],
            vec![Val::from("c-2"), Val::Null, Val::Null, Val::Real(12.5), Val::from("not a day"), Val::Null],
        ],
    }
}

fn query() -> ListQuery {
    ListQuery { filters: vec![("status".into(), "OPEN".into()), ("q".into(), String::new())], sort: Some(("name".into(), true)), limit: 50, offset: 100 }
}

#[test]
fn a_field_is_found_by_its_name_by_underscores_and_by_its_last_part() {
    let r = record(vec![("name", Val::from("Acme")), ("supplier_name", Val::from("Bolt AG")), ("total", Val::Int(5))]);
    let book = crate::store::Book::default();
    let ctx = Ctx { book: &book, today: ctx_day() };
    assert_eq!(r.value("name", &ctx), Value::Text("Acme".into()));
    assert_eq!(r.value("supplier.name", &ctx), Value::Text("Bolt AG".into()));
    assert_eq!(r.value("customer.name", &ctx), Value::Text("Acme".into()));
    assert_eq!(r.value("total", &ctx), Value::Int(5));
    assert_eq!(r.value("nothing", &ctx), Value::Empty);
}

#[test]
fn a_record_of_the_database_is_read_only() {
    let mut r = record(vec![("name", Val::from("Acme"))]);
    let why = r.set("name", "Other").expect_err("read only");
    assert!(why.contains("name"), "{why}");
    assert_eq!(r.get("name"), Some(&Val::from("Acme")));
}

#[test]
fn cells_follow_the_column_type() {
    let rows = two_rows();
    let first = of_row(&rows, 0);
    assert_eq!(cell(&first, &column("total", ColumnType::Currency)), Value::Money(123_456));
    assert_eq!(cell(&first, &column("total", ColumnType::Integer)), Value::Int(123_456));
    assert_eq!(
        cell(&first, &column("due", ColumnType::Date)),
        Value::Date(chrono::NaiveDate::from_ymd_opt(2026, 1, 15).expect("a date"))
    );
    assert_eq!(
        cell(&first, &column("status", ColumnType::Status)),
        Value::Coded { code: "IN_USE".into(), label: "In use".into() }
    );
    let second = of_row(&rows, 1);
    // a real number in an amount column is major units; a day that is none stays text; null is empty
    assert_eq!(cell(&second, &column("total", ColumnType::Currency)), Value::Money(1250));
    assert_eq!(cell(&second, &column("due", ColumnType::Date)), Value::Text("not a day".into()));
    assert_eq!(cell(&second, &column("status", ColumnType::Status)), Value::Empty);
    assert_eq!(cell(&second, &column("name", ColumnType::Text)), Value::Empty);
}

#[test]
fn a_grid_has_one_row_per_record_with_texts_and_sort_values() {
    let _words = crate::l10n::in_english();
    let db = Stub::new(None, two_rows());
    let source = Source { statement: "sales_list_companies".into(), table: "companies".into() };
    let records = list(&db, &source, &query()).expect("rows");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].table, "companies");
    let columns = [column("name", ColumnType::Text), column("total", ColumnType::Currency), column("due", ColumnType::Date)];
    let g = grid(&records, &columns);
    assert_eq!(g.ids, vec!["c-1".to_string(), "c-2".to_string()]);
    assert_eq!(g.text[0], vec!["Acme".to_string(), "1,234.56".to_string(), "2026-01-15".to_string()]);
    assert!(g.sort[0][1] > 1234.0 && g.sort[0][1] < 1235.0);
    assert_eq!(g.text[1][0], "");
}

#[test]
fn a_list_sends_only_the_arguments_the_statement_declares() {
    let source = Source { statement: "sales_list_companies".into(), table: "companies".into() };
    // a statement that declares everything gets the filters, the sort and the page (an empty filter text is none)
    let all = Stub::new(Some(&["status", "q", "sort_by", "sort_order", "limit", "offset"]), Rows::default());
    list(&all, &source, &query()).expect("rows");
    assert_eq!(all.args(), vec!["status", "sort_by", "sort_order", "limit", "offset"]);
    // a statement that declares a filter only gets that filter: no limit, no sort, no offset
    let few = Stub::new(Some(&["status"]), Rows::default());
    list(&few, &source, &query()).expect("rows");
    assert_eq!(few.args(), vec!["status"]);
    // a statement with a limit and no sort
    let limited = Stub::new(Some(&["limit"]), Rows::default());
    list(&limited, &source, &query()).expect("rows");
    assert_eq!(limited.args(), vec!["limit"]);
}

#[test]
fn the_page_is_capped() {
    let db = Stub::new(None, Rows::default());
    let source = Source { statement: "sales_list_companies".into(), table: "companies".into() };
    let q = ListQuery { filters: Vec::new(), sort: None, limit: 1_000_000, offset: 0 };
    list(&db, &source, &q).expect("rows");
    let asked = db.asked.lock().expect("lock");
    let limit = asked[0].1.iter().find(|(n, _)| n == "limit").map(|(_, v)| v.clone());
    assert_eq!(limit, Some(Val::Int(i64::try_from(PAGE_ROWS).expect("small"))));
}

#[test]
fn a_count_reads_the_first_number() {
    let db = Stub::new(None, Rows { columns: vec!["count".into()], rows: vec![vec![Val::Int(41)]] });
    assert_eq!(count(&db, "companies"), Ok(41));
    assert_eq!(db.asked.lock().expect("lock")[0].0, "companies__count");
    let none = Stub::new(None, Rows::default());
    assert_eq!(count(&none, "companies"), Ok(0));
}

#[test]
fn every_table_page_of_the_catalog_has_a_source_and_the_assets_are_not_in_the_database() {
    let (catalog, views) = Catalog::embedded();
    let mut from_queries = 0;
    let mut from_tables = 0;
    let mut asset_pages = 0;
    for page in &catalog.pages {
        let view = views.view(page.view.as_deref().unwrap_or_default()).expect("the view");
        if view.kind != crate::views::ViewKind::Table {
            continue;
        }
        if view.kind_of_records().is_some() {
            asset_pages += 1;
            continue;
        }
        let found = source(&catalog, view).unwrap_or_else(|| panic!("{} has no source", view.id));
        if found.statement.ends_with("__list") {
            from_tables += 1;
            assert_eq!(table_of(&catalog, view).as_deref(), Some(found.table.as_str()));
        } else {
            from_queries += 1;
        }
    }
    assert!(asset_pages >= 4, "{asset_pages}");
    assert!(from_queries + from_tables >= 60, "{from_queries} + {from_tables}");
}
