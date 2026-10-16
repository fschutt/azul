//! `azctl backup`: Turso's tables leave as one encrypted file, and the drill proves the file loads
//! into a database with the very rows it was made from.

use azlin_proto::hrana::Value;

use super::*;

fn export() -> Export {
    let rows = vec![
        vec![
            Value::Integer(1),
            Value::Text("d_alpha".into()),
            Value::Blob(vec![0, 1, 2, 255]),
            Value::Float(1.5),
        ],
        vec![
            Value::Integer(2),
            Value::Null,
            Value::Blob(Vec::new()),
            Value::Float(-0.25),
        ],
    ];
    let cols = vec![
        "id".to_string(),
        "name".to_string(),
        "data".to_string(),
        "ratio".to_string(),
    ];
    Export {
        format: FORMAT.into(),
        env: "test".into(),
        made_at: 1_760_000_000,
        schema: vec![
            SchemaRow {
                kind: "table".into(),
                name: "drives".into(),
                sql:
                    "create table drives(id integer primary key, name text, data blob, ratio real)"
                        .into(),
            },
            SchemaRow {
                kind: "index".into(),
                name: "drives_name".into(),
                sql: "create index drives_name on drives(name)".into(),
            },
        ],
        tables: vec![TableDump::new("drives", cols, &rows)],
    }
}

#[test]
fn an_export_survives_encoding_and_decoding_unchanged() {
    let e = export();
    let bytes = encode(&e).unwrap();
    assert!(
        bytes.len() < serde_json::to_vec(&e).unwrap().len() + 64,
        "compressed"
    );
    assert_eq!(decode(&bytes).unwrap(), e);
}

#[test]
fn the_drill_loads_every_table_and_finds_the_rows_the_export_was_made_from() {
    let d = drill(&export()).unwrap();
    assert!(d.ok, "{d:?}");
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].rows, 2);
    assert!(d.tables[0].matches);
}

#[test]
fn the_drill_notices_a_table_whose_rows_changed_after_the_export() {
    let mut e = export();
    e.tables[0].rows[1][1] = Value::Text("tampered".into()).to_json();
    let d = drill(&e).unwrap();
    assert!(!d.ok);
    assert!(!d.tables[0].matches);
}

#[test]
fn a_table_name_is_quoted_so_it_cannot_carry_sql() {
    assert_eq!(quote_ident("drives"), "\"drives\"");
    assert_eq!(
        quote_ident("a\"; drop table x; --"),
        "\"a\"\"; drop table x; --\""
    );
}

#[test]
fn sqlite_and_turso_internal_tables_stay_out_of_the_export() {
    for name in [
        "sqlite_sequence",
        "sqlite_stat1",
        "_litestream_seq",
        "libsql_wasm_func_table",
    ] {
        assert!(!exported(name), "{name}");
    }
    for name in ["drives", "payment_events", "cluster_maps", "map_keys"] {
        assert!(exported(name), "{name}");
    }
}

#[test]
fn a_restore_into_a_database_that_holds_rows_needs_force() {
    assert!(may_restore(0, false).is_ok());
    assert!(may_restore(12, false).is_err());
    assert!(may_restore(12, true).is_ok());
}

#[test]
fn a_file_that_is_not_an_export_is_refused() {
    assert!(decode(b"not brotli at all").is_err());
    let mut e = export();
    e.format = "something-else".into();
    let bytes = encode(&e).unwrap();
    assert!(decode(&bytes).is_err(), "another format");
}

/// The export lists tables by name, so a child (`drive_claims`) comes before the table its
/// foreign key names (`drives`). A drill and a restore load the parents first, so the rows
/// load with the foreign keys checked.
#[test]
fn a_child_table_loads_after_the_table_its_foreign_key_names() {
    let mut e = export();
    e.schema.insert(
        0,
        SchemaRow {
            kind: "table".into(),
            name: "drive_claims".into(),
            sql: "create table drive_claims(drive integer not null references drives(id), claims integer)"
                .into(),
        },
    );
    let claims = TableDump::new(
        "drive_claims",
        vec!["drive".to_string(), "claims".to_string()],
        &[vec![Value::Integer(2), Value::Integer(5)]],
    );
    e.tables.insert(0, claims);
    let order: Vec<&str> = load_order(&e)
        .unwrap()
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(order, vec!["drives", "drive_claims"]);
    let d = drill(&e).unwrap();
    assert!(d.ok, "{d:?}");
}
