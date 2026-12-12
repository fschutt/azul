use super::*;

use serde_json::json;

/// A database of one answer: every statement returns one row, a transaction runs its closure and
/// reports one touched row. It shows that the traits are usable the way the design says.
struct Probe {
    registry: Registry,
}

struct ProbeTx {
    ran: Vec<String>,
}

impl Tx for ProbeTx {
    fn run(&mut self, statement: &str, _args: &[(&str, Val)]) -> Result<Rows, DbError> {
        self.ran.push(statement.to_string());
        Ok(Rows::default())
    }
}

impl ErpDb for Probe {
    fn registry(&self) -> &Registry {
        &self.registry
    }

    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError> {
        if statement != "get_account" {
            return Err(DbError::UnknownStatement(statement.to_string()));
        }
        Ok(Rows {
            columns: vec!["id".to_string(), "balance".to_string()],
            rows: vec![args.iter().map(|(_, v)| v.clone()).chain([Val::Int(1_190)]).collect()],
        })
    }

    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError> {
        let mut tx = ProbeTx { ran: Vec::new() };
        f(&mut tx)?;
        Ok(Touched(vec![("accounts".to_string(), vec![Val::from("a-1")])]))
    }

    fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError> {
        Ok(Some(vec![("table".to_string(), Val::from(table)), ("pk".to_string(), pk.first().cloned().unwrap_or(Val::Null))]))
    }

    fn integrity_check(&self) -> Result<(), DbError> {
        Ok(())
    }
}

fn probe() -> Probe {
    Probe { registry: Registry::empty() }
}

#[test]
fn the_database_is_object_safe_and_shareable() {
    fn send_sync<T: Send + Sync + ?Sized>() {}
    send_sync::<dyn ErpDb>();
    let boxed: Box<dyn ErpDb> = Box::new(probe());
    let rows = boxed.run("get_account", &[("id", Val::from("a-1"))]).expect("the statement is known");
    assert_eq!(rows.get(0, "id"), Some(&Val::Text("a-1".to_string())));
    assert_eq!(rows.get(0, "balance"), Some(&Val::Int(1_190)));
    assert_eq!(rows.get(1, "id"), None);
    assert_eq!(rows.get(0, "nope"), None);
    assert!(boxed.registry().table("accounts").is_none());
    assert!(boxed.integrity_check().is_ok());
}

#[test]
fn an_unknown_statement_is_an_error_not_a_panic() {
    let error = probe().run("drop_everything", &[]).err().expect("not registered");
    assert_eq!(error, DbError::UnknownStatement("drop_everything".to_string()));
}

#[test]
fn a_transaction_runs_its_closure_and_returns_the_touched_rows() {
    let db = probe();
    let mut calls = 0;
    let touched = db
        .transaction(&mut |tx: &mut dyn Tx| {
            calls += 1;
            tx.run("insert_journal_entry", &[]).map(|_| ())
        })
        .expect("the closure commits");
    assert_eq!(calls, 1);
    assert_eq!(touched, Touched(vec![("accounts".to_string(), vec![Val::Text("a-1".to_string())])]));
}

#[test]
fn an_error_of_the_closure_comes_back_and_touches_nothing() {
    let error = probe()
        .transaction(&mut |_tx: &mut dyn Tx| Err(DbError::Constraint("journal_lines_balanced".to_string())))
        .err()
        .expect("the closure failed");
    assert_eq!(error, DbError::Constraint("journal_lines_balanced".to_string()));
}

#[test]
fn a_row_image_comes_in_column_order() {
    let image = probe().row_image("accounts", &[Val::Int(7)]).expect("known").expect("there");
    assert_eq!(image[0], ("table".to_string(), Val::Text("accounts".to_string())));
    assert_eq!(image[1], ("pk".to_string(), Val::Int(7)));
}

#[test]
fn a_value_goes_to_json_and_back() {
    for value in [
        Val::Null,
        Val::Int(-42),
        Val::Int(i64::MAX),
        Val::Real(2.5),
        Val::Real(1.0),
        Val::Text("Musterstraße 1".to_string()),
        Val::Blob(vec![0, 1, 254, 255]),
        Val::Blob(Vec::new()),
    ] {
        let json = value.to_json();
        assert_eq!(Val::from_json(&json), Ok(value.clone()), "{value:?} as {json}");
    }
    assert_eq!(Val::Blob(vec![0xab, 0x01]).to_json(), json!({ "blob": "ab01" }));
    assert_eq!(Val::Int(1_190).to_json(), json!(1190));
    assert_eq!(Val::Real(f64::NAN).to_json(), json!(null), "a real that is not finite is null");
}

#[test]
fn json_that_is_no_value_is_refused_with_a_reason() {
    for (json, word) in [
        (json!(true), "0 or 1"),
        (json!([1, 2]), "list"),
        (json!({ "a": 1 }), "object"),
        (json!({ "blob": "abc" }), "odd length"),
        (json!({ "blob": "zz" }), "hex digits"),
        (json!({ "blob": 5 }), "object"),
        (json!(18_446_744_073_709_551_615_u64), "64 bits"),
    ] {
        let why = Val::from_json(&json).err().unwrap_or_else(|| panic!("{json} was accepted"));
        assert!(why.contains(word), "{json}: {why}");
    }
}

#[test]
fn a_hex_blob_in_capitals_is_read() {
    assert_eq!(Val::from_json(&json!({ "blob": "AB0f" })), Ok(Val::Blob(vec![0xab, 0x0f])));
}

#[test]
fn a_value_is_made_from_what_the_callers_have() {
    assert_eq!(Val::from(5_i64), Val::Int(5));
    assert_eq!(Val::from("x"), Val::Text("x".to_string()));
    assert_eq!(Val::from(String::from("y")), Val::Text("y".to_string()));
}

#[test]
fn the_default_caps_are_the_designs() {
    assert_eq!(Limits::default(), Limits { max_rows: 100_000, max_text_bytes: 65_536, max_params: 64 });
}

#[test]
fn an_error_says_what_failed_and_holds_no_value() {
    let bad = DbError::BadArgument {
        statement: "get_account".to_string(),
        param: "id".to_string(),
        why: "a text is needed".to_string(),
    };
    assert_eq!(bad.to_string(), "get_account: the argument id is not accepted: a text is needed");
    let many = DbError::TooManyRows { statement: "list_invoices".to_string(), cap: 100_000 };
    assert!(many.to_string().contains("100000"), "{many}");
    assert!(DbError::NotBuilt(ErpError::not_built("LocalDb::open", "L1")).to_string().contains("lane L1"));
    assert!(DbError::Busy.to_string().contains("try again"));
    let boxed: Box<dyn std::error::Error> = Box::new(DbError::ReadOnly);
    assert!(boxed.to_string().contains("read only"));
}

#[test]
fn the_device_state_folder_is_a_folder_of_its_own_per_app() {
    assert_eq!(device_state_dir("azerp"), PathBuf::from("azerp-device-state").join("azerp"));
    assert_ne!(device_state_dir("azerp"), device_state_dir("azmail"));
}

#[test]
fn the_device_state_folder_never_leaves_its_base() {
    for hostile in ["../etc", "/etc/passwd", "a/b", "..", ".", "", "a\\b", "ü"] {
        let dir = device_state_dir(hostile);
        assert_eq!(dir.parent(), Some(std::path::Path::new(DEVICE_STATE_BASE)), "{hostile:?} gave {dir:?}");
        let last = dir.file_name().and_then(|n| n.to_str()).expect("a name");
        assert!(!last.is_empty() && last != ".." && last != ".", "{hostile:?} gave {last:?}");
    }
    let long = device_state_dir(&"x".repeat(500));
    assert_eq!(long.file_name().map(|n| n.len()), Some(64), "the name is capped");
}
