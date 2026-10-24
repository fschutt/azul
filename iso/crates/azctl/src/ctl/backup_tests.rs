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

/// The off-site copy keeps an environment's exports for its days, and the newest always; another
/// environment's exports and any other file are never touched.
#[test]
fn the_copy_keeps_an_environments_exports_for_their_days_and_the_newest_always() {
    let day = 86_400;
    let today = azlin_proto::time::days_from_civil(2026, 10, 19) * day;
    let now = today + 3600;
    let names: Vec<String> = [
        "turso-trial-2026-09-01.azlb",
        "turso-trial-2026-09-18.azlb",
        "turso-trial-2026-09-19.azlb",
        "turso-trial-2026-10-19.azlb",
        "turso-live-2026-01-01.azlb",
        "turso-trial-x-2026-01-01.azlb",
        "turso-trial-2026-13-01.azlb",
        "notes.txt",
    ]
    .map(String::from)
    .to_vec();
    let mut gone = expired("trial", &names, now, 30);
    gone.sort();
    assert_eq!(
        gone,
        vec!["turso-trial-2026-09-01.azlb", "turso-trial-2026-09-18.azlb"],
        "31 and 48 days old go, 30 days old stays"
    );
    let old = vec![
        "turso-trial-2025-01-02.azlb".to_string(),
        "turso-trial-2025-01-01.azlb".to_string(),
    ];
    assert_eq!(
        expired("trial", &old, now, 30),
        vec!["turso-trial-2025-01-01.azlb".to_string()],
        "the newest stays however old"
    );
    assert_eq!(
        export_day("trial", "turso-trial-2026-10-19.azlb"),
        Some(today)
    );
    assert_eq!(export_day("trial", "turso-trial-x-2026-10-19.azlb"), None);
    assert_eq!(
        export_day("trial", "turso-trial-2026-10-19.azlb.part"),
        None
    );
}

/// The daily export runs at its hour, goes off site and into its folder, and its output goes to
/// a log; launchd on macOS, a systemd user timer elsewhere.
#[test]
fn the_daily_export_runs_at_its_hour_and_goes_off_site() {
    let f = schedule_files(
        &["/opt/azctl".to_string()],
        "trial",
        (4, 5),
        "/home/op/.config/azlin/backups/trial",
        "/home/op/.local/state/azlin",
    )
    .unwrap();
    let cmd = "'/opt/azctl' backup export --offsite --dir '/home/op/.config/azlin/backups/trial' --env trial --yes";
    assert_eq!(f.launchd.0, "io.azlin.backup-export.trial.plist");
    assert!(f.launchd.1.contains(cmd), "{}", f.launchd.1);
    assert!(
        f.launchd
            .1
            .contains("<key>Hour</key>\n    <integer>4</integer>")
            && f.launchd
                .1
                .contains("<key>Minute</key>\n    <integer>5</integer>"),
        "{}",
        f.launchd.1
    );
    assert!(f
        .launchd
        .1
        .contains("/home/op/.local/state/azlin/azlin-backup-export-trial.log"));
    assert_eq!(f.systemd_service.0, "azlin-backup-export-trial.service");
    assert!(
        f.systemd_service.1.contains(&format!("ExecStart={cmd}")),
        "{}",
        f.systemd_service.1
    );
    assert_eq!(f.systemd_timer.0, "azlin-backup-export-trial.timer");
    assert!(
        f.systemd_timer.1.contains("OnCalendar=*-*-* 04:05:00"),
        "{}",
        f.systemd_timer.1
    );
    assert!(schedule_files(&["/opt/azctl".to_string()], "a b", (4, 5), "/x", "/y").is_err());
    assert!(schedule_files(&["/opt/azctl".to_string()], "trial", (24, 0), "/x", "/y").is_err());
}

/// Planned from the AzCtl GUI, the daily export runs AzCtl itself as azctl (`--cli`): no azctl
/// binary has to be installed for it.
#[test]
fn the_daily_export_planned_from_azctl_runs_azctl_as_its_cli() {
    let words = [
        "/Applications/AzCtl.app/Contents/MacOS/AzCtl".to_string(),
        "--cli".to_string(),
    ];
    let f = schedule_files(&words, "trial", (4, 5), "/x", "/y").unwrap();
    let cmd = "'/Applications/AzCtl.app/Contents/MacOS/AzCtl' '--cli' backup export --offsite --dir '/x' --env trial --yes";
    assert!(f.launchd.1.contains(cmd), "{}", f.launchd.1);
    assert!(
        f.systemd_service.1.contains(&format!("ExecStart={cmd}")),
        "{}",
        f.systemd_service.1
    );
}
