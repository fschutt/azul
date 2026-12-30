//! `azctl backup`: Turso's tables leave as one encrypted file, and the drill proves the file loads
//! into a database with the very rows it was made from.

use std::sync::LazyLock;

use azlin_proto::backup::exported;
use azlin_proto::hrana::Value;

use super::*;

/// The program's schema, and beside it the tables that only these tests have: columns of every
/// kind, and a child whose name comes after its parent's.
static WITH_TEST_TABLES: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{}\n\
        create table if not exists kinds(id integer primary key, txt text, data blob, ratio real, n integer);\n\
        create table if not exists kind_refs(id integer primary key autoincrement, kind integer not null references kinds(id), note text);\n\
        create index if not exists kind_refs_kind on kind_refs(kind);\n\
        create trigger if not exists kinds_frozen before update on kinds begin select raise(abort, 'frozen'); end;\n\
        create table if not exists aparent(id integer primary key, note text);\n\
        create table if not exists zchild(id integer primary key, parent integer not null references aparent(id));\n",
        azlin_proto::schema::all()
    )
});

/// `e` as the program takes it in, with the tables of these tests among its own.
fn taken(e: &Export) -> anyhow::Result<Loadable> {
    loadable_in(e.clone(), WITH_TEST_TABLES.as_str())
}

fn drill(e: &Export) -> anyhow::Result<DrillReport> {
    super::drill(&taken(e)?)
}

async fn restore_into<H: azlin_proto::hrana::HttpPost>(
    db: &Client<H>,
    e: &Export,
    force: bool,
) -> anyhow::Result<u64> {
    super::restore_into(db, &Restorable(taken(e)?), force).await
}

async fn restore_recorded(
    ctl: &Ctl,
    e: &Export,
    force: bool,
    detail: &str,
) -> anyhow::Result<(u64, Option<String>)> {
    super::restore_recorded(ctl, &Restorable(taken(e)?), force, detail).await
}

/// The export of `db`, with the tables of these tests among the program's own.
async fn read_export<H: azlin_proto::hrana::HttpPost>(
    db: &Client<H>,
    env: &str,
    now: i64,
) -> Result<Export, azlin_proto::hrana::HranaError> {
    let mut ours = azlin_proto::schema::tables();
    ours.extend(["kinds", "kind_refs", "aparent", "zchild"].map(String::from));
    Ok(Export {
        format: azlin_proto::backup::FORMAT.into(),
        env: env.to_string(),
        made_at: now,
        tables: azlin_proto::backup::read_tables(db, &ours).await?,
    })
}

/// The key a server signs its exports with.
fn servers_key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[21; 32])
}

/// The daily export that a server makes at `made_at`, signed with its `key`, while no two maps are in dispute.
async fn server_exports<H: HttpPost>(
    db: &Client<H>,
    copy: &azinit::s3d::offsite::DavClient,
    plan: &azinit::s3d::turso_export::Plan,
    key: &ed25519_dalek::SigningKey,
    made_at: i64,
) -> azinit::s3d::turso_export::Done {
    let trash = || azinit::s3d::placed::Trash {
        may_delete: azinit::s3d::map::MayDelete::Yes,
        anew_from: None,
    };
    let now = azlin_proto::units::UnixSecs::new(made_at);
    azinit::s3d::turso_export::export_to(db, copy, plan, key, now, trash)
        .await
        .unwrap()
}

fn export() -> Export {
    let rows = vec![
        vec![
            Value::Text("v1".into()),
            Value::Text("cloud-x86/kernel".into()),
            Value::Integer(0),
            Value::Blob(vec![0, 1, 2, 255]),
        ],
        vec![
            Value::Text("v1".into()),
            Value::Text("cloud-x86/kernel".into()),
            Value::Integer(1),
            Value::Blob(Vec::new()),
        ],
    ];
    let cols = ["version", "target", "seq", "bytes"]
        .map(String::from)
        .to_vec();
    Export {
        format: FORMAT.into(),
        env: "test".into(),
        made_at: 1_760_000_000,
        tables: vec![TableDump::new("release_blobs", cols, &rows)],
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

/// TESTREVIEW27 backup_tests.rs:73: tampering made both halves of `matches` false, so the reload
/// half - the proof a backup loads back as it was made - never failed on its own. Here the export
/// is consistent with its digest, and the load changes a value: TEXT '007' into an integer column
/// comes back as 7.
#[test]
fn the_drill_fails_when_a_reload_differs_from_the_export() {
    let mut e = export();
    e.tables.push(TableDump::new(
        "service_status",
        vec!["service".to_string(), "reported_at".to_string()],
        &[vec![
            Value::Text("token-server".into()),
            Value::Text("007".into()),
        ]],
    ));
    let t = e.tables.last().unwrap();
    assert_eq!(
        digest(&t.cols, &t.rows),
        t.blake3,
        "the export agrees with its own digest"
    );
    let d = drill(&e).unwrap();
    let status = d
        .tables
        .iter()
        .find(|t| t.name == "service_status")
        .unwrap();
    assert!(!status.matches, "the reload gave 7 for '007': {d:?}");
    assert!(!d.ok);
    let blobs = d.tables.iter().find(|t| t.name == "release_blobs").unwrap();
    assert!(blobs.matches, "the other table loads as it was made");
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

/// TESTREVIEW27 (backup_tests.rs:113): a brotli stream that inflates past the cap is refused
/// after reading one byte more than it, never to its end: a few KiB of zeros that unpack to the
/// cap plus one are "larger than" the cap, the cap itself is not (it is no JSON, so another
/// error); and the node's seal refuses an export over its cap and seals one at it.
#[test]
fn an_export_that_inflates_past_its_cap_is_refused() {
    const CAP: u64 = 1 << 20;
    let zeros = |n: u64| {
        let mut out = Vec::new();
        {
            let mut w = brotli::CompressorWriter::new(&mut out, 4096, 1, 22);
            let chunk = vec![0u8; 64 * 1024];
            let mut left = n;
            while left > 0 {
                let take = left.min(chunk.len() as u64) as usize;
                w.write_all(&chunk[..take]).unwrap();
                left -= take as u64;
            }
        }
        out
    };
    let over = zeros(CAP + 1);
    assert!(over.len() < 64 * 1024, "a small file: {} bytes", over.len());
    let e = decode_capped(&over, CAP).unwrap_err().to_string();
    assert!(e.contains("larger than"), "{e}");
    let at = decode_capped(&zeros(CAP), CAP).unwrap_err().to_string();
    assert!(
        !at.contains("larger than"),
        "the cap itself is taken in: {at}"
    );
    // a real export round-trips under a cap it fits
    let bytes = encode(&export()).unwrap();
    assert!(decode_capped(&bytes, CAP).is_ok());
    // the node's seal: over its cap refused, at it sealed
    let recipient = Recipients::parse(std::iter::once(
        "age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p",
    ))
    .unwrap();
    let json = serde_json::to_vec(&export()).unwrap().len() as u64;
    let refused =
        azinit::s3d::turso_export::seal_capped(&export(), &recipient, &servers_key(), json - 1)
            .unwrap_err();
    assert!(refused.contains("more than"), "{refused}");
    assert!(
        azinit::s3d::turso_export::seal_capped(&export(), &recipient, &servers_key(), json).is_ok()
    );
}

/// The export lists tables by name, so a child (`drive_claims`) comes before the table its
/// foreign key names (`drives`). A drill and a restore load the parents first, so the rows
/// load with the foreign keys checked.
#[test]
fn a_child_table_loads_after_the_table_its_foreign_key_names() {
    let mut e = export();
    let drives = TableDump::new(
        "drives",
        [
            "id",
            "bucket",
            "block_id",
            "tier",
            "quota_bytes",
            "created_at",
        ]
        .map(String::from)
        .to_vec(),
        &[vec![
            Value::Text("d_1".into()),
            Value::Text("d-1".into()),
            Value::Integer(1),
            Value::Text("100GB".into()),
            Value::Integer(1),
            Value::Integer(1),
        ]],
    );
    let claims = TableDump::new(
        "drive_claims",
        ["drive", "ticket_hash", "claims"]
            .map(String::from)
            .to_vec(),
        &[vec![
            Value::Text("d_1".into()),
            Value::Text("h".into()),
            Value::Integer(5),
        ]],
    );
    e.tables = vec![claims, drives];
    let order: Vec<String> = load_order(&taken(&e).unwrap())
        .unwrap()
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert_eq!(order, ["drives", "drive_claims"]);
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
    let mut gone = expired("trial", &names, now, azlin_proto::units::Days::new(30));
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
        expired("trial", &old, now, azlin_proto::units::Days::new(30)),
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
    let [(name, plist)] = &f.launchd[..] else { panic!("one agent: {f:?}") };
    assert_eq!(name, "io.azlin.backup-export.trial.plist");
    let words = ["/opt/azctl", "backup", "export", "--offsite", "--dir", "/home/op/.config/azlin/backups/trial", "--env", "trial", "--yes"];
    let listed: String = words.iter().map(|word| format!("    <string>{word}</string>\n")).collect();
    assert!(plist.contains(&format!("  <array>\n{listed}  </array>")), "{plist}");
    let cmd = words.map(|word| format!("\"{word}\"")).join(" ");
    assert!(
        plist.contains("<key>Hour</key>\n    <integer>4</integer>") && plist.contains("<key>Minute</key>\n    <integer>5</integer>"),
        "{plist}"
    );
    assert!(plist.contains("/home/op/.local/state/azlin/azlin-backup-export-trial.log"));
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
    let cmd = "\"/Applications/AzCtl.app/Contents/MacOS/AzCtl\" \"--cli\" \"backup\" \"export\" \"--offsite\" \"--dir\" \"/x\" \"--env\" \"trial\" \"--yes\"";
    let plist = &f.launchd[0].1;
    assert!(plist.contains("<string>/Applications/AzCtl.app/Contents/MacOS/AzCtl</string>\n    <string>--cli</string>\n    <string>backup</string>"), "{plist}");
    assert!(
        f.systemd_service.1.contains(&format!("ExecStart={cmd}")),
        "{}",
        f.systemd_service.1
    );
}

// ---- the server's daily export (B10): made on the node, opened and restored by the operator ----

/// The client's transport straight into the Turso stand-in's handler.
#[derive(Clone)]
struct Direct(std::sync::Arc<crate::localdb::Standin>);

impl azlin_proto::hrana::HttpPost for Direct {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        Box::pin(async move {
            let path = url.trim_start_matches("http://db.test");
            let r = self.0.handle("POST", path, None, &body);
            Ok((r.status, r.body))
        })
    }
}

/// [`Direct`], refusing an answer over the pinned sqld's limit as sqld does
/// (`--max-response-size`, [`azlin_proto::release::SQLD_MAX_RESPONSE_BYTES`]).
#[derive(Clone)]
struct Capped(Direct);

impl azlin_proto::hrana::HttpPost for Capped {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        Box::pin(async move {
            let (status, body) = self.0.post_json(url, bearer, body).await?;
            if body.len() > azlin_proto::release::SQLD_MAX_RESPONSE_BYTES.to_usize() {
                return Ok((500, br#"{"message":"Response is too large"}"#.to_vec()));
            }
            Ok((status, body))
        })
    }
}

/// K8-1: the export reads a table in pages cut by bytes. A stored release file of 10 MiB (ten
/// 1 MiB rows of `release_blobs`) was one page of 500 rows, about 14 MB of JSON: sqld refuses an
/// answer over 10 MB, so every export (the server's daily one, `azctl backup`) failed from then
/// on. The export holds the file now, and a restore writes back the same database.
#[tokio::test]
async fn k8_1_an_export_of_a_stored_release_fits_sqld_s_answer_limit_and_restores() {
    let dir = tempfile::tempdir().unwrap();
    let open = |name: &str| {
        let db = crate::localdb::Standin::open(Some(&dir.path().join(name)), None).unwrap();
        Client::new(
            Capped(Direct(std::sync::Arc::new(db))),
            "http://db.test",
            None,
        )
    };
    let db = open("turso");
    db.apply_schema(super::super::control::SCHEMA_SQL)
        .await
        .unwrap();
    db.execute_many(&[super::super::schema::record_version(1_790_000_000)])
        .await
        .unwrap();
    let file: Vec<u8> = (0..10 * azlin_proto::release::BLOB_CHUNK)
        .map(|i| (i % 251) as u8)
        .collect();
    for s in azlin_proto::release::blob_stmts("v9", "cloud-x86", &file) {
        db.execute_many(&[s]).await.unwrap();
    }
    // the limit holds: the ten rows in one answer (the old page of 500) are refused
    assert!(
        db.query("select * from release_blobs", vec![])
            .await
            .is_err(),
        "an answer of about 14 MB passed the 10 MB limit"
    );
    let ex = read_export(&db, "trial", 1_790_000_000).await.unwrap();
    let blobs = ex
        .tables
        .iter()
        .find(|t| t.name == "release_blobs")
        .expect("release_blobs is exported");
    assert_eq!(blobs.rows.len(), 10);
    let restored = open("restored");
    // with the program's own tables, as a person restores it: those of these tests stay out
    let whole = Restorable(loadable(ex.clone()).unwrap());
    super::restore_into(&restored, &whole, false).await.unwrap();
    let back = azlin_proto::release::read_blob(&restored, "v9", "cloud-x86", 64 << 20)
        .await
        .unwrap();
    assert!(back == file, "the release file comes back byte for byte");
    let again = read_export(&restored, "trial", 1_790_000_000)
        .await
        .unwrap();
    assert!(again.tables == ex.tables, "the restored database differs");
}

/// A Turso stand-in kept in `dir`, and its client.
fn turso_in(dir: &std::path::Path) -> Client<Direct> {
    let db = crate::localdb::Standin::open(Some(dir), None).unwrap();
    Client::new(Direct(std::sync::Arc::new(db)), "http://db.test", None)
}

/// The program's tables, and one row in them.
async fn one_status(db: &Client<Direct>) {
    db.apply_schema(super::super::control::SCHEMA_SQL)
        .await
        .unwrap();
    db.execute(
        "insert into service_status(service, reported_at, token_until) values('token-server', 1, 2)",
        vec![],
    )
    .await
    .unwrap();
}

/// The control plane's schema (every schema file, triggers and all) with rows of every
/// kind of value, a child table whose foreign key names its parent, and a table with a trigger
/// that refuses updates.
async fn fill(db: &Client<Direct>) {
    db.apply_schema(WITH_TEST_TABLES.as_str()).await.unwrap();
    db.execute_many(&[super::super::schema::record_version(1_790_000_000)])
        .await
        .unwrap();
    for sql in [
        "insert into master_generations(gen, pubkey, activated_at, created_at) values(0, 'PK', 1, 1)",
        "insert into service_status(service, reported_at, token_until) values('token-server', 1790000000, 1795000000)",
        "insert into canary_runs(at, bucket, ok, written, verified, lost, wrong, unreadable, detail) values(1790000100, 'canary', 1, 4, 4, 0, 0, 0, null)",
    ] {
        db.execute(sql, vec![]).await.unwrap();
    }
    for i in 0..1200i64 {
        let stmt = Stmt::new(
            "insert into kinds(id, txt, data, ratio, n) values(?,?,?,?,?)",
            vec![
                Value::Integer(i * 3 + 1),
                if i % 7 == 0 {
                    Value::Null
                } else {
                    Value::Text(format!("d_{i} \"quoted\" ünïcode"))
                },
                Value::Blob((0..(i % 50) as u8).collect()),
                Value::Float(i as f64 / 8.0 - 3.25),
                Value::Integer(i64::MAX - i),
            ],
        );
        db.transaction(&[stmt]).await.unwrap();
    }
    for i in 0..40i64 {
        let id = format!("d_{i} \"quoted\" ünïcode");
        db.transaction(&[
            Stmt::new(
                "insert into drives(id, bucket, block_id, tier, quota_bytes, period_until, created_at) values(?, ?, 1, '100GB', ?, ?, 1)",
                vec![
                    Value::Text(id.clone()),
                    Value::Text(format!("d-{i}")),
                    Value::Integer(i64::MAX - i),
                    if i % 7 == 0 {
                        Value::Null
                    } else {
                        Value::Integer(i)
                    },
                ],
            ),
            Stmt::new(
                "insert into drive_claims(drive, ticket_hash) values(?, 'h')",
                vec![Value::Text(id)],
            ),
        ])
        .await
        .unwrap();
    }
    for s in azlin_proto::release::blob_stmts("v9", "cloud-x86", &[7, 0, 255]) {
        db.execute_many(&[s]).await.unwrap();
    }
    for i in 0..30i64 {
        db.execute(
            "insert into kind_refs(kind, note) values(?, ?)",
            vec![Value::Integer(i * 3 + 1), Value::Text(format!("n{i}"))],
        )
        .await
        .unwrap();
    }
}

/// B10: the server's daily export goes off site encrypted to the secrets repo's recipients; the
/// operator's identity opens it, its drill passes, and restored into the wiped database it gives
/// back every table, row and schema entry it was made from.
#[tokio::test]
async fn the_servers_export_restores_into_a_wiped_database_identical_to_what_it_was_made_from() {
    azinit::util::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    let turso = dir.path().join("turso");
    let db = turso_in(&turso);
    fill(&db).await;
    // the off-site target
    let dav = std::sync::Arc::new(
        crate::davmock::Dav::new(&dir.path().join("dav"), Some("u1:pw")).unwrap(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/azlin/", listener.local_addr().unwrap());
    tokio::spawn(crate::davmock::serve_listener(dav, listener));
    // the operator's identity; the server's node.toml names its recipient only
    let identity = age::x25519::Identity::generate();
    let cfg = azlin_proto::node_toml::OffsiteToml {
        url: Some(url),
        user: Some("u1".into()),
        password: Some("pw".into()),
        env: Some("trial".into()),
        recipients: vec![identity.to_public().to_string()],
        ..Default::default()
    };
    let plan = azinit::s3d::turso_export::plan_of(&cfg, azlin_proto::units::Days::new(30)).unwrap();
    let copy = azinit::s3d::offsite::DavClient::new(
        &cfg,
        azinit::util::http::build_client(std::time::Duration::from_secs(30)),
    )
    .unwrap();
    let made_at = azlin_proto::time::days_from_civil(2026, 10, 29) * 86_400 + 4000;
    let done = server_exports(&db, &copy, &plan, &servers_key(), made_at).await;
    assert_eq!(done.name, "turso-trial-2026-10-29.azlb");
    assert!(done.tables > 20 && done.rows >= 84, "{done:?}");
    let before = azlin_proto::backup::read_export(&db, "trial", made_at)
        .await
        .unwrap();
    // the operator fetches it from the copy and opens it with the identity
    let file = copy
        .get(
            &format!("backups/{}", done.name),
            None,
            azlin_proto::units::ByteSize::gib(1),
        )
        .await
        .unwrap()
        .expect("the export is in the copy");
    assert_eq!(file.len(), done.size.to_usize());
    assert!(
        super::super::secrets::decrypt_with(&age::x25519::Identity::generate(), &file).is_err(),
        "another identity cannot open it"
    );
    let plain = super::super::secrets::decrypt_with(&identity, &file).unwrap();
    let (maker, packed) = azlin_proto::backup::signed_by(&plain).expect("the server signed it");
    assert_eq!(
        maker,
        azlin_proto::b64(servers_key().verifying_key().as_bytes())
    );
    let ex = decode(packed).unwrap();
    assert_eq!(ex, before, "the file holds what the database held");
    let d = drill(&ex).unwrap();
    assert!(d.ok, "{d:?}");
    // the database is wiped: its files go, a new empty one stands in its place
    drop(db);
    std::fs::remove_dir_all(&turso).unwrap();
    let db = turso_in(&turso);
    let empty = azlin_proto::backup::read_export(&db, "trial", made_at)
        .await
        .unwrap();
    assert!(empty.tables.is_empty(), "wiped");
    let written = restore_into(&db, &ex, false).await.unwrap();
    assert_eq!(written as usize, done.rows);
    let after = azlin_proto::backup::read_export(&db, "trial", made_at)
        .await
        .unwrap();
    for (a, b) in after.tables.iter().zip(&before.tables) {
        assert_eq!(a, b, "table {}", b.name);
    }
    assert_eq!(after, before, "identical");
    // the restored database works as the old one did: its trigger, its foreign keys
    assert!(db
        .execute("update master_generations set pubkey = 'x'", vec![])
        .await
        .is_err());
    // a second restore into the now full database needs --force
    assert!(restore_into(&db, &ex, false).await.is_err());
}

/// B10: the age file the server makes opens with the `age` crate at every size around its
/// 64 KiB chunks, for each of several recipients.
#[test]
fn the_servers_age_encryption_opens_with_the_age_crate() {
    let ids: Vec<age::x25519::Identity> =
        (0..3).map(|_| age::x25519::Identity::generate()).collect();
    let recipients: Vec<[u8; 32]> = ids
        .iter()
        .map(|i| azlin_proto::age::parse_recipient(&i.to_public().to_string()).unwrap())
        .collect();
    for n in [0usize, 1, 65_535, 65_536, 65_537, 200_000] {
        let plain: Vec<u8> = (0..n).map(|i| (i % 253) as u8).collect();
        let sealed = azlin_proto::age::encrypt(&recipients, &plain).unwrap();
        for id in &ids {
            assert_eq!(
                super::super::secrets::decrypt_with(id, &sealed).unwrap(),
                plain,
                "{n} bytes"
            );
        }
    }
}

/// B10: what node.toml's `[offsite]` must name for the export: a URL, a plain environment and
/// recipients that parse; each missing one says what to do.
#[test]
fn the_servers_export_needs_its_target_environment_and_recipients() {
    let id = age::x25519::Identity::generate();
    let full = azlin_proto::node_toml::OffsiteToml {
        url: Some("https://dav.example.net/azlin/".into()),
        env: Some("trial".into()),
        recipients: vec![id.to_public().to_string()],
        ..Default::default()
    };
    let plan = azinit::s3d::turso_export::plan_of(&full, azlin_proto::units::Days::new(0)).unwrap();
    assert_eq!(plan.env, "trial");
    assert_eq!(
        plan.keep,
        azlin_proto::units::Days::new(1),
        "at least a day"
    );
    for (broken, says) in [
        (
            azlin_proto::node_toml::OffsiteToml {
                url: None,
                ..full.clone()
            },
            "url",
        ),
        (
            azlin_proto::node_toml::OffsiteToml {
                env: None,
                ..full.clone()
            },
            "env",
        ),
        (
            azlin_proto::node_toml::OffsiteToml {
                env: Some("../x".into()),
                ..full.clone()
            },
            "env",
        ),
        (
            azlin_proto::node_toml::OffsiteToml {
                recipients: Vec::new(),
                ..full.clone()
            },
            "recipients",
        ),
        (
            azlin_proto::node_toml::OffsiteToml {
                recipients: vec!["age1notarecipient".into()],
                ..full.clone()
            },
            "age1",
        ),
    ] {
        let e = azinit::s3d::turso_export::plan_of(&broken, azlin_proto::units::Days::new(30))
            .unwrap_err();
        assert!(e.contains(says), "{e}");
    }
}

/// TESTREVIEW27 (turso_export_tests.rs:17): the last export is read below a stamp a clock that
/// ran ahead wrote, so one export stamped a year ahead does not stop every node's daily export
/// for a year; the stamp ahead is named apart. Over the control schema, in SQL.
#[tokio::test]
async fn the_last_export_is_read_below_a_stamp_far_ahead_and_the_stamp_is_named() {
    use azinit::s3d::turso_export::{due, last_export};
    let dir = tempfile::tempdir().unwrap();
    let db = turso_in(dir.path());
    db.apply_schema(super::super::control::SCHEMA_SQL)
        .await
        .unwrap();
    let now = 1_791_590_400i64;
    let day = 86_400i64;
    let event = |at: i64, level: &str| {
        Stmt::new(
            "insert into node_events(node_id, at, level, kind, message, count) values(1, ?, ?, 'backup_export', 'the control database went off site', 1)",
            vec![Value::Integer(at), Value::Text(level.into())],
        )
    };
    for s in [
        event(now - 2 * day, "info"),
        event(now - 600, "warn"),
        event(now + 365 * day, "info"),
    ] {
        db.execute_many(&[s]).await.unwrap();
    }
    let (last, ahead) = last_export(&db, now).await.unwrap();
    assert_eq!(
        last,
        Some(now - 2 * day),
        "the newest export a clock could have made"
    );
    assert_eq!(ahead, Some(now + 365 * day), "the one ahead is named");
    assert!(due(last, now), "two days old: due");
    // a stamp a little ahead (a clock a few minutes fast) still counts
    db.execute_many(&[event(now + 600, "info")]).await.unwrap();
    let (last, _) = last_export(&db, now).await.unwrap();
    assert_eq!(last, Some(now + 600));
    assert!(!due(last, now));
    assert!(
        600 <= azinit::util::stamp::STEP.to_i64(),
        "ten minutes is within the step the read allows"
    );
}

/// D11 (`planning/architecture.md` 1.4 rule 2 and 2.17; X-DELTA-DESYNC1-2): the last export is read below the SAME bound `due` judges by,
/// a step of the clock (`util::stamp::STEP`). With a bound of its own (an hour) a stamp 11 to 60 minutes ahead was read as the newest export
/// and judged to have no age: every node exported again at every poll until the stamp was behind the clock. Now such a stamp is named apart
/// and the export is read from the ones before it, which are a day old: due, once. Over the control schema, in SQL.
#[tokio::test]
async fn d11_the_last_export_is_read_below_the_step_the_due_test_judges_by() {
    use azinit::s3d::turso_export::{due, last_export};
    let dir = tempfile::tempdir().unwrap();
    let db = turso_in(dir.path());
    db.apply_schema(super::super::control::SCHEMA_SQL)
        .await
        .unwrap();
    let now = 1_791_590_400i64;
    let day = 86_400i64;
    let step = azinit::util::stamp::STEP.to_i64();
    let event = |at: i64| {
        Stmt::new(
            "insert into node_events(node_id, at, level, kind, message, count) values(1, ?, 'info', 'backup_export', 'the control database went off site', 1)",
            vec![Value::Integer(at)],
        )
    };
    for at in [now - 2 * day, now + step + 1, now + 1_800, now + 3_600] {
        db.execute_many(&[event(at)]).await.unwrap();
    }
    let (last, ahead) = last_export(&db, now).await.unwrap();
    assert_eq!(
        last,
        Some(now - 2 * day),
        "a stamp over a step ahead is not the newest export"
    );
    assert_eq!(ahead, Some(now + 3_600), "the newest one ahead is named");
    assert!(due(last, now), "two days old: due, and once");
    db.execute_many(&[event(now + step)]).await.unwrap();
    let (last, _) = last_export(&db, now).await.unwrap();
    assert_eq!(last, Some(now + step), "a step ahead still counts");
    assert!(!due(last, now), "it was just now");
}

/// [`Direct`], running `then(n)` on the stand-in right after answering the `n`th request whose
/// body holds `after`: rows written between two of the export's reads.
#[derive(Clone)]
struct Between {
    db: Direct,
    /// The request after whose answer the statements run: the page query of a table's rows.
    after: &'static str,
    /// The statements to run after its `n`th answer (from 0); none: nothing more.
    then: std::sync::Arc<dyn Fn(usize) -> Vec<String> + Send + Sync>,
    /// How many answers of `after` went out.
    hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl azlin_proto::hrana::HttpPost for Between {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        Box::pin(async move {
            let text = String::from_utf8_lossy(&body).to_string();
            let hit = text.contains(self.after);
            let answer = self.db.post_json(url, bearer, body).await?;
            if hit {
                let n = self.hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                for sql in (self.then)(n) {
                    let run = serde_json::json!({"baton": null, "requests": [
                        {"type": "execute", "stmt": {"sql": sql}}, {"type": "close"}]});
                    let r = self.db.0.handle(
                        "POST",
                        "/v2/pipeline",
                        None,
                        &serde_json::to_vec(&run).unwrap(),
                    );
                    assert_eq!(r.status, 200, "{sql}");
                }
            }
            Ok(answer)
        })
    }
}

/// TESTREVIEW27 (backup_tests.rs:372): every page and table of an export is its own request, so
/// rows written while it runs land in some tables' reads and not others'. A parent and its child
/// written between the two tables' reads leave no child naming a parent the export lacks (the
/// child table is read first); a parent and its child deleted between them get the export read
/// again. Either way the drill finds every foreign key whole. A dangling reference the database
/// holds itself is no reason to refuse the export: it is said by the drill. Before, the parent
/// was read first and the new child named a row the export did not have.
#[tokio::test]
async fn an_export_taken_while_rows_are_written_restores_with_every_foreign_key_whole() {
    let dir = tempfile::tempdir().unwrap();
    let standin = std::sync::Arc::new(
        crate::localdb::Standin::open(Some(&dir.path().join("t")), None).unwrap(),
    );
    let plain = Client::new(Direct(standin.clone()), "http://db.test", None);
    for sql in [
        "create table aparent(id integer primary key, note text)",
        "create table zchild(id integer primary key, parent integer not null references aparent(id))",
        "insert into aparent(id, note) values(1, 'one'), (2, 'two')",
        "insert into zchild(id, parent) values(10, 1), (20, 2)",
    ] {
        plain.execute(sql, vec![]).await.unwrap();
    }
    // the rows of the child table, read first (TESTREVIEW27 backup_tests.rs:768: the hook fired
    // after zchild's size listing, before its rows, so a deleted child was never read and the
    // re-read never ran)
    const CHILD_ROWS: &str = r#"\"zchild\" where rowid > ? and rowid <="#;
    let between = |then: Box<dyn Fn(usize) -> Vec<String> + Send + Sync>| {
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let http = Between {
            db: Direct(standin.clone()),
            after: CHILD_ROWS,
            then: std::sync::Arc::from(then),
            hits: hits.clone(),
        };
        (Client::new(http, "http://db.test", None), hits)
    };
    let once = |sqls: &'static [&'static str]| -> Box<dyn Fn(usize) -> Vec<String> + Send + Sync> {
        Box::new(move |n| {
            if n == 0 {
                sqls.iter().map(|s| s.to_string()).collect()
            } else {
                Vec::new()
            }
        })
    };
    let made_at = 1_790_000_000;
    let rows_of = |ex: &Export, table: &str| -> usize {
        ex.tables
            .iter()
            .find(|t| t.name == table)
            .map_or(0, |t| t.rows.len())
    };
    let ids_of = |ex: &Export, table: &str| -> Vec<serde_json::Value> {
        ex.tables
            .iter()
            .find(|t| t.name == table)
            .map(|t| t.rows.iter().filter_map(|r| r.first().cloned()).collect())
            .unwrap_or_default()
    };
    // a parent and its child written between the reads
    let (db, hits) = between(once(&[
        "insert into aparent(id, note) values(3, 'new')",
        "insert into zchild(id, parent) values(30, 3)",
    ]));
    let ex = read_export(&db, "trial", made_at).await.unwrap();
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one pass"
    );
    let d = drill(&ex).unwrap();
    assert!(d.ok && d.dangling.is_empty(), "{d:?}");
    assert_eq!(
        (rows_of(&ex, "aparent"), rows_of(&ex, "zchild")),
        (3, 2),
        "the child read first"
    );
    // a parent and its child deleted after the child's rows were read: the parent's read lacks
    // the parent the child names, so the export is read again, and holds neither
    let (db, hits) = between(once(&[
        "delete from zchild where parent = 1",
        "delete from aparent where id = 1",
    ]));
    let ex = read_export(&db, "trial", made_at).await.unwrap();
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "read again after the delete"
    );
    let d = drill(&ex).unwrap();
    assert!(d.ok && d.dangling.is_empty(), "{d:?}");
    assert_eq!((rows_of(&ex, "aparent"), rows_of(&ex, "zchild")), (2, 2));
    assert!(
        !ids_of(&ex, "zchild")
            .iter()
            .any(|v| v.to_string().contains("10")),
        "child 10: {:?}",
        ids_of(&ex, "zchild")
    );
    assert!(
        !ids_of(&ex, "aparent")
            .iter()
            .any(|v| v.to_string().contains("\"1\"") || *v == serde_json::json!(1)),
        "parent 1: {:?}",
        ids_of(&ex, "aparent")
    );
    // rows that keep changing with every read: each pass reads children whose parents go before
    // the parents' read, one more each time - the export is refused, never written half
    let churn: Box<dyn Fn(usize) -> Vec<String> + Send + Sync> = Box::new(|n| {
        let mut sql = vec![
            "delete from zchild where id >= 1000".to_string(),
            "delete from aparent where id >= 1000".to_string(),
        ];
        for k in 0..=n + 1 {
            // never an id an earlier pass (or the seed, 1000) read: its children must dangle
            let id = 1000 + (n + 1) * 100 + k * 10;
            sql.push(format!(
                "insert into aparent(id, note) values({id}, 'churn')"
            ));
            sql.push(format!("insert into zchild(id, parent) values({id}, {id})"));
        }
        sql
    });
    // the first pass already reads churned children: seed them before it
    for sql in [
        "insert into aparent(id, note) values(1000, 'churn')",
        "insert into zchild(id, parent) values(1000, 1000)",
    ] {
        plain.execute(sql, vec![]).await.unwrap();
    }
    let (db, hits) = between(churn);
    let refused = read_export(&db, "trial", made_at).await;
    let e = refused.expect_err("an export whose reads keep changing");
    assert!(format!("{e}").contains("not whole"), "{e}");
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        azlin_proto::backup::EXPORT_TRIES
    );
    for sql in [
        "delete from zchild where id >= 1000",
        "delete from aparent where id >= 1000",
    ] {
        plain.execute(sql, vec![]).await.unwrap();
    }
    // a reference the database holds itself: kept as it is, and said (the stand-in enforces
    // foreign keys, as sqld does: off for the one row only)
    for sql in [
        "pragma foreign_keys = off",
        "insert into zchild(id, parent) values(40, 77)",
        "pragma foreign_keys = on",
    ] {
        plain.execute(sql, vec![]).await.unwrap();
    }
    let ex = read_export(&plain, "trial", made_at).await.unwrap();
    let d = drill(&ex).unwrap();
    assert!(d.ok, "{d:?}");
    assert_eq!(d.dangling, ["zchild -> aparent: 1 row(s)"], "{d:?}");
}

/// The off-site copy with `stale` (an earlier day's unfinished upload), `today` (today's) and
/// `other` (another environment's) parts in `backups/`, served from `dir`.
async fn copy_with_parts(
    dir: &std::path::Path,
) -> (
    azlin_proto::node_toml::OffsiteToml,
    azinit::s3d::offsite::DavClient,
) {
    let dav =
        std::sync::Arc::new(crate::davmock::Dav::new(&dir.join("dav"), Some("u1:pw")).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/azlin/", listener.local_addr().unwrap());
    tokio::spawn(crate::davmock::serve_listener(dav, listener));
    let cfg = azlin_proto::node_toml::OffsiteToml {
        url: Some(url),
        user: Some("u1".into()),
        password: Some("pw".into()),
        env: Some("trial".into()),
        recipients: vec![age::x25519::Identity::generate().to_public().to_string()],
        ..Default::default()
    };
    let copy = azinit::s3d::offsite::DavClient::new(
        &cfg,
        azinit::util::http::build_client(std::time::Duration::from_secs(30)),
    )
    .unwrap();
    copy.ready().await.unwrap();
    for n in [
        "turso-trial-2026-10-20.azlb.part",
        "turso-trial-2026-10-29.azlb.part",
        "turso-prod-2026-10-20.azlb.part",
    ] {
        copy.put_bytes(
            &format!("backups/{n}"),
            bytes::Bytes::from_static(b"half an upload"),
        )
        .await
        .unwrap();
    }
    (cfg, copy)
}

/// DURABLE27 round 2: an export upload a crash or a cut connection stopped before its rename
/// stayed in the copy for good (the pruning takes exports only). The server's next export
/// deletes an earlier day's; another environment's stays, and its own leaves no part.
#[tokio::test]
async fn a_stale_part_upload_is_deleted_by_the_next_export() {
    azinit::util::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    let db = turso_in(&dir.path().join("turso"));
    one_status(&db).await;
    let (cfg, copy) = copy_with_parts(dir.path()).await;
    let plan = azinit::s3d::turso_export::plan_of(&cfg, azlin_proto::units::Days::new(30)).unwrap();
    let made_at = azlin_proto::time::days_from_civil(2026, 10, 29) * 86_400 + 4000;
    let done = server_exports(&db, &copy, &plan, &servers_key(), made_at).await;
    assert_eq!(
        done.pruned,
        vec!["turso-trial-2026-10-20.azlb.part".to_string()]
    );
    let mut left = copy.list("backups/").await.unwrap();
    left.sort();
    assert_eq!(
        left,
        vec![
            "turso-prod-2026-10-20.azlb.part".to_string(),
            "turso-trial-2026-10-29.azlb".to_string(),
        ]
    );
}

/// DURABLE27 round 2: `backup export --offsite` put the file straight to the export's name, so
/// a cut-off upload stood as the newest export (the one the pruning always keeps), and an
/// earlier day's unfinished upload stayed for good. It goes through a part renamed once whole
/// now, and the stale part goes with the expired exports.
#[tokio::test]
async fn a_stale_part_upload_is_deleted_by_the_next_operator_export() {
    let dir = tempfile::tempdir().unwrap();
    let (_cfg, copy) = copy_with_parts(dir.path()).await;
    let now = azlin_proto::time::days_from_civil(2026, 10, 29) * 86_400 + 4000;
    let (at, gone) = super::super::offsite::put_export(
        &copy,
        "trial",
        "turso-trial-2026-10-29.azlb",
        b"the whole export".to_vec(),
        now,
        azlin_proto::units::Days::new(30),
    )
    .await
    .unwrap();
    assert_eq!(at, "backups/turso-trial-2026-10-29.azlb");
    assert_eq!(gone, vec!["turso-trial-2026-10-20.azlb.part".to_string()]);
    let mut left = copy.list("backups/").await.unwrap();
    left.sort();
    assert_eq!(
        left,
        vec![
            "turso-prod-2026-10-20.azlb.part".to_string(),
            "turso-trial-2026-10-29.azlb".to_string(),
        ]
    );
    let file = copy
        .get(&at, None, azlin_proto::units::ByteSize::mib(1))
        .await
        .unwrap();
    assert_eq!(file.as_deref(), Some(&b"the whole export"[..]));
}

/// DURABLE27 round 2: a scheduled export a crash cut off left its staging file in the exports'
/// folder for good; the next export's pruning deletes an earlier day's and keeps today's.
#[test]
fn a_staging_file_a_crashed_export_left_in_the_folder_is_pruned() {
    let dir = tempfile::tempdir().unwrap();
    let now = azlin_proto::time::days_from_civil(2026, 10, 29) * 86_400 + 4000;
    let old = "turso-trial-2026-10-21.azlb.0123456789abcdef.0.new";
    let today = "turso-trial-2026-10-29.azlb.0123456789abcdef.1.new";
    for n in [old, today, "turso-trial-2026-10-28.azlb"] {
        std::fs::write(dir.path().join(n), b"x").unwrap();
    }
    let gone = prune_dir(dir.path(), "trial", now, azlin_proto::units::Days::new(30)).unwrap();
    assert_eq!(gone, vec![old.to_string()]);
    assert!(!dir.path().join(old).exists());
    assert!(dir.path().join(today).exists());
    assert!(dir.path().join("turso-trial-2026-10-28.azlb").exists());
}

/// A database whose row counts fail (an I/O error, not a missing table), and every statement it
/// was sent.
#[derive(Clone, Default)]
struct CountsFail(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl azlin_proto::hrana::HttpPost for CountsFail {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        let text = String::from_utf8_lossy(&body).into_owned();
        self.0.lock().unwrap().push(text.clone());
        Box::pin(async move {
            let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            let results: Vec<serde_json::Value> = v["requests"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|r| {
                    let sql = r["stmt"]["sql"].as_str().unwrap_or("");
                    if sql.starts_with("select count(*)") {
                        serde_json::json!({"type": "error", "error": {"message": "disk I/O error"}})
                    } else {
                        serde_json::json!({"type": "ok", "response": {"type": "execute",
                            "result": {"cols": [], "rows": [], "affected_row_count": 0}}})
                    }
                })
                .collect();
            Ok((
                200,
                serde_json::to_vec(&serde_json::json!({ "results": results })).unwrap(),
            ))
        })
    }
}

/// K5 (TESTREVIEW27): a restore counts the rows the database holds first and needs --force
/// over any. A count that fails (an I/O error, not a missing table) refuses the restore before
/// anything is written; before the fix it counted 0, and a populated database got an older
/// export's rows by `insert or replace` without --force.
#[tokio::test]
async fn a_count_that_fails_refuses_the_restore() {
    use super::super::schema::{EPOCH, VERSION};
    let sent = CountsFail::default();
    let db = Client::new(sent.clone(), "http://local", None);
    let r = restore_into(&db, &export_at(EPOCH, VERSION), false).await;
    let all = sent.0.lock().unwrap().clone();
    assert!(
        all.iter().any(|b| b.contains("select count(*)")),
        "setup: the count was asked and failed (the fault fired)"
    );
    let e = r.expect_err("K5: a restore whose row count failed went ahead");
    assert!(e.to_string().contains("nothing was restored"), "{e:#}");
    assert!(
        !all.iter().any(|b| b.contains("insert or replace")),
        "K5: rows were written over a database that could not be counted"
    );
}

// ---- X-DELTA-OPS-CMD-7: the disaster restore as the runbook describes it ------------------------

/// A database as `schema apply` leaves it: the schema files applied and the schema's version
/// row written, nothing else.
async fn applied(db: &Client<Direct>) {
    db.apply_schema(super::super::control::SCHEMA_SQL)
        .await
        .unwrap();
    db.execute_many(&[super::super::schema::record_version(1_790_000_000)])
        .await
        .unwrap();
}

async fn rows_of(db: &Client<Direct>, table: &str) -> i64 {
    db.query(&format!("select count(*) as n from {table}"), vec![])
        .await
        .unwrap()
        .first()
        .map(|r| r.i64("n"))
        .unwrap()
}

/// The export of a used database: data, and the audit trail it kept.
async fn export_of_a_used_database(dir: &std::path::Path) -> Export {
    use super::super::audit::{append_stmts, entry_hash, AuditKey};
    let src = turso_in(&dir.join("old"));
    fill(&src).await;
    let key = AuditKey::of(azlin_proto::keys::Seed([7; 32]));
    let first = append_stmts(&key, "felix", "", 100, "ctl:felix", "node-add", None);
    let h1 = entry_hash("", 100, "ctl:felix", "node-add", None, &key.id);
    let second = append_stmts(&key, "felix", &h1, 101, "ctl:felix", "bucket-set", None);
    src.execute_many(&first).await.unwrap();
    src.execute_many(&second).await.unwrap();
    read_export(&src, "live", 1_790_000_000).await.unwrap()
}

/// The runbook: make a new database, restore. A database `schema apply` made holds the schema's
/// version row (`schema_meta`) and, once a live command's audit row went in, that row and the
/// operator's audit key: AzCtl's restore counted every table, so it refused for good ("holds 2
/// rows") and `--force` became the routine step of a disaster recovery, which is the one guard
/// against an old export over a database in use. The setup tables are no data now.
#[tokio::test]
async fn x_delta_ops_cmd_7_a_database_that_schema_apply_made_takes_the_restore_without_force() {
    let dir = tempfile::tempdir().unwrap();
    let ex = export_of_a_used_database(dir.path()).await;
    assert!(
        ex.tables
            .iter()
            .any(|t| t.name == "rollout_log" && t.rows.len() == 2),
        "setup: the export carries the audit trail"
    );
    let fresh = turso_in(&dir.path().join("new"));
    applied(&fresh).await;
    assert_eq!(
        rows_of(&fresh, "schema_meta").await,
        1,
        "setup: schema apply wrote its row"
    );
    // the operator's own audit row and key stand in it too (a live command's guard wrote them)
    {
        use super::super::audit::{append_stmts, AuditKey};
        let mine = AuditKey::of(azlin_proto::keys::Seed([9; 32]));
        let row = append_stmts(&mine, "me", "", 5, "ctl:me", "live backup restore", None);
        fresh.execute_many(&row).await.unwrap();
    }
    assert_eq!(existing_rows(&fresh, &ex, false).await.unwrap(), 0);
    let written = restore_into(&fresh, &ex, false)
        .await
        .expect("X-DELTA-OPS-CMD-7: a database only schema apply set up needed --force");
    assert!(written > 1200, "the data came back: {written}");
    assert_eq!(rows_of(&fresh, "kinds").await, 1200);
    // a database that holds data still needs --force
    let e = restore_into(&fresh, &ex, false)
        .await
        .expect_err("a database in use");
    assert!(e.to_string().contains("--force"), "{e:#}");
    assert!(existing_rows(&fresh, &ex, false).await.unwrap() > 0);
}

/// `existing_rows`: data counts, the setup tables do not, a table that is not there is 0, and a
/// count that fails is an error (not 0, as AzCtl's own loop had it) unless the run forces.
#[tokio::test]
async fn x_delta_ops_cmd_7_existing_rows_counts_data_and_not_the_setup_tables() {
    let dir = tempfile::tempdir().unwrap();
    let ex = export_of_a_used_database(dir.path()).await;
    // no tables at all: a new database
    let empty = turso_in(&dir.path().join("empty"));
    assert_eq!(existing_rows(&empty, &ex, false).await.unwrap(), 0);
    // only the setup tables hold rows
    let db = turso_in(&dir.path().join("setup"));
    applied(&db).await;
    assert_eq!(existing_rows(&db, &ex, false).await.unwrap(), 0);
    // one row of data
    db.execute(
        "insert into service_status(service, reported_at, token_until) values('token-server', 1, 2)",
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(existing_rows(&db, &ex, false).await.unwrap(), 1);
    // the setup tables are the four the doc names (the restore's own lease row is one of them,
    // X-DELTA-NODE2-10), and nothing else is exempt
    assert_eq!(
        SETUP_TABLES,
        ["schema_meta", "rollout_log", "operator_keys", "leases"]
    );
    // a count that fails: an error without --force (the typed plan used to read it as 0)
    let sent = CountsFail::default();
    let failing = Client::new(sent.clone(), "http://local", None);
    let e = existing_rows(&failing, &export(), false)
        .await
        .expect_err("a count that failed is no 0");
    assert!(e.to_string().contains("nothing was restored"), "{e:#}");
    assert_eq!(
        existing_rows(&failing, &export(), true).await.unwrap(),
        0,
        "--force goes on"
    );
}

/// A restored audit row never replaces one the target holds: the trail is append-only, and
/// `insert or replace` takes no delete trigger's refusal. The target's own row (id 1) stays; the
/// restored row of the same id is dropped.
#[tokio::test]
async fn x_delta_ops_cmd_7_a_restore_never_replaces_an_audit_row_the_target_holds() {
    use super::super::audit::{append_stmts, AuditKey};
    let dir = tempfile::tempdir().unwrap();
    let ex = export_of_a_used_database(dir.path()).await;
    let db = turso_in(&dir.path().join("new"));
    applied(&db).await;
    let mine = AuditKey::of(azlin_proto::keys::Seed([9; 32]));
    db.execute_many(&append_stmts(
        &mine,
        "me",
        "",
        5,
        "ctl:me",
        "my own action",
        None,
    ))
    .await
    .unwrap();
    restore_into(&db, &ex, false).await.expect("restored");
    let rows = db
        .query("select id, action from rollout_log order by id", vec![])
        .await
        .unwrap();
    let actions: Vec<(i64, String)> = rows
        .iter()
        .map(|r| (r.i64("id"), r.str("action")))
        .collect();
    assert_eq!(
        actions.first(),
        Some(&(1, "my own action".to_string())),
        "X-DELTA-OPS-CMD-7: the target's audit row was replaced: {actions:?}"
    );
}

/// The restore, then its audit row (live): the row is the LAST of the restored trail. The command
/// used to write it first (the live guard), into a database that then took the restored rows over
/// it: "the most destructive live command leaves no row of its own". Through the call the CLI and
/// AzCtl both make.
#[test]
fn x_delta_ops_cmd_7_the_restore_records_itself_after_the_restored_trail() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "live", |ctl| async move {
        let src_dir = tempfile::tempdir().unwrap();
        let ex = export_of_a_used_database(src_dir.path()).await;
        let before: Vec<_> = ex
            .tables
            .iter()
            .filter(|t| t.name == "rollout_log")
            .flat_map(|t| t.rows.clone())
            .collect();
        assert_eq!(before.len(), 2);
        // a new database: no tables yet, which the restore creates (no `schema apply` before it)
        let (written, warning) = restore_recorded(&ctl, &ex, false, "turso-live.azlb (made now)")
            .await
            .expect("restored");
        assert!(written > 1200);
        assert_eq!(warning, None, "the row went in");
        let rows = ctl
            .client
            .query(
                "select id, action, detail, prev_hash, hash from rollout_log order by id",
                vec![],
            )
            .await
            .unwrap();
        let log: Vec<(String, Option<String>, String, String)> = rows
            .iter()
            .map(|r| {
                (
                    r.str("action"),
                    r.opt_str("detail"),
                    r.str("prev_hash"),
                    r.str("hash"),
                )
            })
            .collect();
        assert_eq!(
            log.len(),
            3,
            "the two restored rows and the restore's own: {log:?}"
        );
        assert_eq!(log[0].0, "node-add");
        assert_eq!(log[1].0, "bucket-set");
        assert_eq!(log[2].0, "live backup restore");
        assert!(
            log[2]
                .1
                .as_deref()
                .is_some_and(|d| d.contains("turso-live.azlb")),
            "{log:?}"
        );
        assert_eq!(log[2].2, log[1].3, "chained after the newest restored row");
    });
}

/// Outside live nothing is recorded: trial's restore writes no audit row (it never did).
#[test]
fn x_delta_ops_cmd_7_a_restore_into_trial_records_nothing() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let src_dir = tempfile::tempdir().unwrap();
        let ex = export_of_a_used_database(src_dir.path()).await;
        let (_, warning) = restore_recorded(&ctl, &ex, false, "x")
            .await
            .expect("restored");
        assert_eq!(warning, None);
        let n = ctl
            .client
            .query("select count(*) as n from rollout_log", vec![])
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
            .unwrap();
        assert_eq!(n, 2, "only the restored trail");
    });
}

/// An export of `drives` with a `schema_meta` row at (`epoch`, `version`): what a database
/// `schema apply` set up and a build of that schema exported.
fn export_at(epoch: i64, version: i64) -> Export {
    let mut e = export();
    let cols = ["id", "epoch", "version", "applied_at"]
        .map(String::from)
        .to_vec();
    let row = vec![
        Value::Integer(1),
        Value::Integer(epoch),
        Value::Integer(version),
        Value::Integer(1_760_000_000),
    ];
    e.tables.push(TableDump::new("schema_meta", cols, &[row]));
    e
}

/// X-DELTA-OPS-CMD-7 (what 4f1c649b2 named as "not done"): the restore of an export made by a build
/// whose schema this one does not know wrote the tables and the rows first, and the next connect
/// refused the database with the data in it ("update azctl first"). The export's `schema_meta` row is
/// read before the first write: a newer version, a later epoch, an earlier one (before a squash) and
/// a row that does not read are refused in the operator's sentence, with nothing written; the same
/// schema goes in. An older version is refused too: the rows go into this program's tables, never
/// into tables that the file describes. So is an export without the row: it was restored, and every
/// later command refused the database as one from before the versions.
#[tokio::test]
async fn x_delta_ops_cmd_7_an_export_of_a_schema_this_build_cannot_use_is_refused_before_it_writes()
{
    use super::super::schema::{export_refusal, EPOCH, VERSION};
    let dir = tempfile::tempdir().unwrap();
    let silent = export_refusal(&export()).expect("an export without the table");
    assert!(silent.contains("nothing was written"), "{silent}");
    let mut emptied = export_at(EPOCH, VERSION);
    for t in emptied
        .tables
        .iter_mut()
        .filter(|t| t.name == "schema_meta")
    {
        t.rows.clear();
    }
    assert!(export_refusal(&emptied).is_some(), "without the row");
    assert_eq!(export_refusal(&export_at(EPOCH, VERSION)), None);
    let older = export_refusal(&export_at(EPOCH, VERSION - 1)).expect("an older version");
    assert!(older.contains("nothing was written"), "{older}");
    let newer = export_refusal(&export_at(EPOCH, VERSION + 1)).expect("a newer version");
    assert!(
        newer.contains("newer AzCtl/azctl")
            && newer.contains("update AzCtl/azctl first")
            && newer.contains("nothing was written"),
        "{newer}"
    );
    let later = export_refusal(&export_at(EPOCH + 1, 1)).expect("a later epoch");
    assert!(later.contains("newer AzCtl/azctl"), "{later}");
    if EPOCH > 0 {
        let before = export_refusal(&export_at(EPOCH - 1, 5)).expect("before a squash");
        assert!(before.contains("squashed"), "{before}");
    }
    let mut broken = export_at(EPOCH, VERSION);
    if let Some(cell) = broken
        .tables
        .iter_mut()
        .find(|t| t.name == "schema_meta")
        .and_then(|t| t.rows.first_mut())
        .and_then(|r| r.get_mut(2))
    {
        *cell = serde_json::json!({ "type": "text", "value": "x" });
    }
    let unread = export_refusal(&broken).expect("a row that does not read");
    assert!(unread.contains("does not read"), "{unread}");
    // the epoch cell is there and is no number: a row that does not read, and not "epoch 0" (which
    // an unread cell defaulted to, and which is only what a table WITHOUT the column means)
    let mut garbled = export_at(EPOCH, VERSION);
    if let Some(cell) = garbled
        .tables
        .iter_mut()
        .find(|t| t.name == "schema_meta")
        .and_then(|t| t.rows.first_mut())
        .and_then(|r| r.get_mut(1))
    {
        *cell = serde_json::json!({ "type": "text", "value": "x" });
    }
    let unread = export_refusal(&garbled).expect("an epoch cell that does not read");
    assert!(
        unread.contains("does not read") && unread.contains("integer epoch"),
        "{unread}"
    );
    // through the restore the CLI and AzCtl both run: the database is left as it was
    let db = turso_in(&dir.path().join("new"));
    let e = restore_into(&db, &export_at(EPOCH, VERSION + 1), false)
        .await
        .expect_err("an export of a newer schema");
    assert!(e.to_string().contains("update AzCtl/azctl first"), "{e:#}");
    let tables = db
        .query(
            "select count(*) as n from sqlite_master where type = 'table'",
            vec![],
        )
        .await
        .unwrap()
        .first()
        .map(|r| r.i64("n"))
        .unwrap();
    assert_eq!(
        tables, 0,
        "nothing was written (the old restore made the tables and loaded the rows first)"
    );
    restore_into(&db, &export_at(EPOCH, VERSION), false)
        .await
        .expect("an export of this schema goes in");
}

/// What the audit row says: the file's name, not its folder, and when the export was made.
#[test]
fn x_delta_ops_cmd_7_the_audit_detail_names_the_file_and_not_its_folder() {
    let d = restore_detail(
        std::path::Path::new("/Users/me/secret-folder/turso-live-2026-11-06.azlb"),
        &Export {
            made_at: 1_790_000_000,
            ..export()
        },
    );
    assert!(d.starts_with("turso-live-2026-11-06.azlb (made 20"), "{d}");
    assert!(!d.contains("secret-folder"), "{d}");
}

/// X-AR1-7: a restore is one run at a time. Two restores over one database interleave their
/// `insert or replace` pages (a `--force` restore of a big database is a long run). The database
/// that has tables has a `leases` table: while another restore holds the lease the second is
/// refused before it writes a row; a database without tables has no lease to take (the restore
/// into a new database, above, needs none).
#[test]
fn x_ar1_7_a_restore_is_refused_while_another_restore_holds_the_lease() {
    use super::super::operation::{OpKind, Operation};
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let src_dir = tempfile::tempdir().unwrap();
        let ex = export_of_a_used_database(src_dir.path()).await;
        let other = Operation::begin(&ctl, OpKind::Restore, "database")
            .await
            .expect("the first restore's lease");
        let e = restore_recorded(&ctl, &ex, true, "x")
            .await
            .expect_err("another restore is running");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        let kinds = ctl
            .client
            .query("select count(*) as n from kinds", vec![])
            .await;
        assert!(
            kinds.is_err(),
            "a table of the export was created before the lease was asked"
        );
        other.end().await;
        // free again: the restore goes (the database holds only its set-up rows)
        let (written, warning) = restore_recorded(&ctl, &ex, true, "x")
            .await
            .expect("restored");
        assert!(written > 1200 && warning.is_none());
    });
}

/// X-DELTA-NODE2-10: `restore_recorded` takes its own `leases` row (one restore at a time, X-AR1-7)
/// and THEN the restore counts what the target holds - the lease row among it, since `leases` is a
/// table of every export and was no setup table. The typed plan counted before it took the lease
/// and passed; the run then refused ("the target holds 1 rows") and `--force` became the routine
/// step of the disaster recovery the runbook describes, the one guard against an old export over a
/// database in use. Through `restore_recorded`, on a database `schema apply` made, with `force =
/// false`: the lease is no data. The control at the same size: a database that holds data still
/// needs `--force`, with the lease or without. RED by the fix reverted (`leases` not a setup
/// table): the restore is refused with "the target holds 1 rows".
#[test]
fn x_delta_node2_10_a_database_schema_apply_made_takes_the_typed_restore_without_force() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let src_dir = tempfile::tempdir().unwrap();
        let ex = export_of_a_used_database(src_dir.path()).await;
        assert!(
            ex.tables.iter().any(|t| t.name == "leases"),
            "setup: the export carries the leases table"
        );
        let (written, warning) = restore_recorded(&ctl, &ex, false, "x").await.expect(
            "a database schema apply made refused the restore: its own lease row counted as data",
        );
        assert!(written > 1200 && warning.is_none(), "{written} {warning:?}");
        // a database that holds data still needs --force, the lease row or not
        let e = restore_recorded(&ctl, &ex, false, "x")
            .await
            .expect_err("a database in use");
        assert!(format!("{e:#}").contains("--force"), "{e:#}");
    });
}

// ---- the recipients of the server's export (REVIEW28 B4-8) ---------------------------------------

use azinit::s3d::turso_export::{recipients_of, Source, RECIPIENTS_KEY};
use azlin_proto::sealed_file::Recipients;

fn lines_of(ids: &[&age::x25519::Identity]) -> Vec<String> {
    ids.iter().map(|i| i.to_public().to_string()).collect()
}

fn keys_of(ids: &[&age::x25519::Identity]) -> Recipients {
    Recipients::parse(lines_of(ids).iter().map(String::as_str)).unwrap()
}

/// The export a server makes once the operator's identity has its strong form: sealed to it, opened
/// by it and by nobody else; and a server that still has only node.toml's older list goes on with
/// that one, which the age identity kept beside it opens.
#[test]
fn a_servers_export_is_sealed_to_the_strong_identity_once_the_row_names_it() {
    use super::super::secrets::{decrypt_with, Identity};
    let older = age::x25519::Identity::generate();
    let mine = Identity::generate();
    let row = format!("{} {}", older.to_public(), mine.public());
    let (to, source) = recipients_of(&lines_of(&[&older]), Some(&row)).unwrap();
    assert_eq!(source, Source::Row);
    let file = azinit::s3d::turso_export::seal(&export(), &to, &servers_key()).unwrap();
    assert!(azlin_proto::sealed_file::is_sealed_file(&file));
    assert_eq!(
        decode(
            azlin_proto::backup::signed_by(&decrypt_with(&mine, &file).unwrap())
                .expect("signed")
                .1
        )
        .unwrap(),
        export()
    );
    assert!(decrypt_with(&older, &file).is_err());
    assert!(decrypt_with(&Identity::generate(), &file).is_err());
}

/// B4-8: the export is encrypted to node_config's recipients when the row is there. node.toml's
/// list was written once, at provisioning: a recipient added later (the backup identity, after a
/// lost laptop) opened no export a server made, and nothing warned.
#[tokio::test]
async fn b4_8_the_servers_export_is_encrypted_to_the_node_config_recipients() {
    use azinit::s3d::turso_export::{plan_of, plan_with};
    azinit::util::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    let db = turso_in(&dir.path().join("turso"));
    one_status(&db).await;
    let (mut cfg, copy) = copy_with_parts(dir.path()).await;
    let (a, b) = (
        age::x25519::Identity::generate(),
        age::x25519::Identity::generate(),
    );
    // node.toml names A, as provisioning wrote it; the operator added B later (the row)
    cfg.recipients = lines_of(&[&a]);
    let row = lines_of(&[&a, &b]).join(",");
    let days = azlin_proto::units::Days::new(30);
    let made_at = azlin_proto::time::days_from_civil(2026, 10, 29) * 86_400 + 4000;
    let open = |id: &age::x25519::Identity, file: &[u8]| {
        super::super::secrets::decrypt_with(id, file).map(|p| {
            let (_, packed) = azlin_proto::backup::signed_by(&p).expect("signed");
            decode(packed).unwrap()
        })
    };
    let get = |name: &str| {
        let copy = &copy;
        let at = format!("backups/{name}");
        async move {
            copy.get(&at, None, azlin_proto::units::ByteSize::mib(8))
                .await
                .unwrap()
                .expect("the export is in the copy")
        }
    };
    // without the row: A alone opens it (the old behaviour, the fallback)
    let old = plan_of(&cfg, days).unwrap();
    assert_eq!(old.source, Source::Toml);
    let first = server_exports(&db, &copy, &old, &servers_key(), made_at).await;
    let file = get(&first.name).await;
    assert!(open(&a, &file).is_ok());
    assert!(open(&b, &file).is_err(), "B is not a recipient yet");
    // with the row: both open the next day's
    let plan = plan_with(&cfg, days, Some(&row)).unwrap();
    assert_eq!(plan.source, Source::Row);
    let next = server_exports(&db, &copy, &plan, &servers_key(), made_at + 86_400).await;
    let file = get(&next.name).await;
    let (by_a, by_b) = (open(&a, &file).unwrap(), open(&b, &file).unwrap());
    assert_eq!(by_a, by_b);
    assert!(by_a.tables.iter().any(|t| t.name == "service_status"));
    // the success event names the set it was encrypted to, comparable with the repo's
    let set = keys_of(&[&a, &b]).digest();
    assert!(
        next.to.contains("2 recipient(s)") && next.to.contains(&set),
        "{}",
        next.to
    );
    assert!(first.to.contains("1 recipient(s)"), "{}", first.to);
    assert_ne!(first.to, next.to);
    assert_eq!(RECIPIENTS_KEY, "backup_recipients");
}

/// B4-8: where an export's recipients come from - the row first, node.toml's list while there is
/// no row, and node.toml's with the reason when the row names nobody that parses; neither source
/// naming a recipient is an error that says what writes each.
#[test]
fn b4_8_the_recipients_come_from_node_config_then_node_toml() {
    let (a, b, c) = (
        age::x25519::Identity::generate(),
        age::x25519::Identity::generate(),
        age::x25519::Identity::generate(),
    );
    let toml = lines_of(&[&a]);
    // no row, a blank row: node.toml's
    for row in [None, Some(""), Some("  ")] {
        let (keys, source) = recipients_of(&toml, row).unwrap();
        assert_eq!((keys, source), (keys_of(&[&a]), Source::Toml), "{row:?}");
    }
    // a row replaces the list; blanks around the commas and a repeat do not matter
    let row = format!(" {} , {},{}, ", b.to_public(), c.to_public(), b.to_public());
    let (keys, source) = recipients_of(&toml, Some(&row)).unwrap();
    assert_eq!((keys, source), (keys_of(&[&b, &c]), Source::Row));
    // node.toml may name none when the row does
    let (keys, source) = recipients_of(&[], Some(&row)).unwrap();
    assert_eq!((keys, source), (keys_of(&[&b, &c]), Source::Row));
    // a row that does not parse: node.toml's list, and why
    let (keys, source) = recipients_of(&toml, Some("age1notarecipient")).unwrap();
    assert_eq!(keys, keys_of(&[&a]));
    assert!(
        matches!(&source, Source::TomlRowUnusable(why) if why.contains("age1")),
        "{source:?}"
    );
    // a row of one good key and one bad is not half used
    let half = format!("{},age1bad", b.to_public());
    let (keys, source) = recipients_of(&toml, Some(&half)).unwrap();
    assert_eq!(keys, keys_of(&[&a]));
    assert!(matches!(source, Source::TomlRowUnusable(_)));
    // nothing anywhere
    for (toml, row, says) in [
        (vec![], None, "azctl secrets add-recipient"),
        (vec![], Some(","), "names none"),
        (vec![], Some("age1bad"), "names none"),
        (vec!["age1bad".to_string()], Some("age1bad"), "do not parse"),
    ] {
        let e = recipients_of(&toml, row).unwrap_err();
        assert!(e.contains("recipients") && e.contains(says), "{e}");
    }
}

/// B4-8: a recipient set has a short name that ignores order and repeats and differs for a
/// different set: what the event says a server encrypted to, for the operator to compare with the
/// repo's set without any key.
#[test]
fn b4_8_a_recipient_set_has_a_short_name_that_ignores_order_and_repeats() {
    let (a, b) = (
        age::x25519::Identity::generate(),
        age::x25519::Identity::generate(),
    );
    let ab = keys_of(&[&a, &b]).digest();
    assert_eq!(ab.len(), 8);
    assert!(ab.chars().all(|c| c.is_ascii_hexdigit()), "{ab}");
    assert_eq!(keys_of(&[&b, &a]).digest(), ab);
    assert_eq!(keys_of(&[&a, &b, &a]).digest(), ab);
    assert_ne!(keys_of(&[&a]).digest(), ab);
}

// ---- the export a server made, opened here (REVIEW28 B4-8) ---------------------------------------

/// The row `azctl check` shows for each thing the proof can find.
#[test]
fn b4_8_the_row_is_green_for_an_export_that_opens_and_red_for_one_that_does_not() {
    use azlin_proto::hwcheck::Level;
    let level = |n: &NodeExport| node_export_row(n).level;
    assert_eq!(level(&NodeExport::NotNamed), Level::Green);
    assert_eq!(
        level(&NodeExport::Opened {
            name: "turso-trial-2026-11-06.azlb".into(),
            made_at: 1_793_000_000,
            tables: 31,
        }),
        Level::Green
    );
    assert_eq!(level(&NodeExport::NoneYet), Level::Amber);
    assert_eq!(
        level(&NodeExport::Unread {
            why: "the keychain is locked".into()
        }),
        Level::Amber,
        "an identity that cannot be read is no verdict on the file"
    );
    let red = node_export_row(&NodeExport::NotOpened {
        name: "turso-trial-2026-11-06.azlb".into(),
        why: "age: no matching keys".into(),
    });
    assert_eq!(red.id, "node_export");
    assert_eq!(red.level, Level::Red);
    assert!(red.title.contains("turso-trial-2026-11-06.azlb"), "{red:?}");
    assert!(red.detail.contains("no matching keys"), "{red:?}");
    assert!(red.fix.contains("add-recipient"), "{red:?}");
    let green = node_export_row(&NodeExport::NotNamed);
    assert!(green.fix.is_empty(), "a green row asks nothing: {green:?}");
}

/// B4-8: `azctl check` opens the newest export a server made with this computer's key. Before,
/// nothing opened it: a server that encrypted to a recipient set this key is not in left a backup
/// nobody could read, and `backup-stale` (which counts exports) stayed green.
#[test]
fn b4_8_the_newest_export_a_server_made_is_opened_with_this_computers_key() {
    use super::super::faulty_db_tests::{fail_from, with_faulty_db_keys};
    use super::super::keychain::tests::Counting;
    use super::super::keychain::Keyring;
    use azinit::s3d::turso_export::plan_with;
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().to_path_buf();
    let store = std::sync::Arc::new(Counting::default());
    let keys = std::sync::Arc::new(Keyring::new(store.clone()));
    let vars = [(
        "AZLIN_SECRET_TRIAL_TOKEN_MASTER",
        azlin_proto::master::MasterKey::new(0, [3; 32]).entry(),
    )];
    let held = store.clone();
    with_faulty_db_keys(
        &state.clone(),
        "trial",
        &vars,
        fail_from("a statement that is never sent", 0),
        Some(keys),
        move |ctl| async move {
            azinit::util::install_crypto_provider();
            let store = held;
            // the operator: a local secrets repo and its age identity
            let mut cfg = crate::ctl::config::CtlConfig::default();
            let init = super::super::secrets::init(&mut cfg, true).expect("secrets init --local");
            // the off-site copy, and the target the secrets repo names
            let dav = std::sync::Arc::new(
                crate::davmock::Dav::new(&state.join("dav"), Some("u1:pw")).unwrap(),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/azlin/", listener.local_addr().unwrap());
            tokio::spawn(crate::davmock::serve_listener(dav, listener));
            for (k, v) in [("url", url.as_str()), ("user", "u1"), ("password", "pw")] {
                super::super::secrets::set(&cfg, &format!("trial/offsite.{k}"), v).unwrap();
            }
            let node_toml = |recipients: Vec<String>| azlin_proto::node_toml::OffsiteToml {
                url: Some(url.clone()),
                user: Some("u1".into()),
                password: Some("pw".into()),
                env: Some("trial".into()),
                recipients,
                ..Default::default()
            };
            let ours = node_toml(vec![init.public_key.clone()]);
            let copy = azinit::s3d::offsite::DavClient::new(
                &ours,
                azinit::util::http::build_client(std::time::Duration::from_secs(30)),
            )
            .unwrap();
            copy.ready().await.unwrap();
            // the control database the servers export, and the node_config that names them
            ctl.apply_schema().await.unwrap();
            let server_db = turso_in(&state.join("turso"));
            one_status(&server_db).await;
            let days = azlin_proto::units::Days::new(30);
            let day = |d: u32| azlin_proto::time::days_from_civil(2026, 11, d) * 86_400 + 4000;
            let cfg = &cfg;
            let proof = || node_export(cfg, "trial", &ctl);
            // no server is named
            assert_eq!(proof().await, NodeExport::NotNamed);
            // the server's own row, with the key it signs its exports with
            let (block, _) = ctl
                .block_create("b1", "http://b1.test", 2, 1, "local")
                .await
                .unwrap();
            // named as `azctl node-config` does it: signed, and after the first cluster, which
            // refuses a new database that holds a row without our signature
            ctl.node_config_set("turso_export_nodes", "1")
                .await
                .unwrap();
            let server = azlin_proto::control::Node {
                id: 1,
                block_id: block.id,
                slot: 0,
                name: "n1".into(),
                sign_pubkey: azlin_proto::b64(servers_key().verifying_key().as_bytes()),
                mesh_id: String::new(),
                box_pubkey: "box".into(),
                cluster_addr: "10.0.0.1:7000".into(),
                public_url: "http://n1.test".into(),
                desired_release: None,
                created_at: 1,
                ipv4: None,
                ipv6: None,
                site: None,
                profile: None,
                datacenter: None,
            };
            let insert = azlin_proto::rowsig::node_insert(
                &azlin_proto::master::MasterKey::new(0, [3; 32]),
                &server,
                1,
            );
            ctl.client.transaction(&[insert]).await.unwrap();
            // named, and the copy holds nothing yet
            assert_eq!(proof().await, NodeExport::NoneYet);
            // a server exports on the 3rd, encrypted to the repo's set: it opens
            let plan = plan_with(&ours, days, None).unwrap();
            let made = server_exports(&server_db, &copy, &plan, &servers_key(), day(3)).await;
            match proof().await {
                NodeExport::Opened { name, tables, .. } => {
                    assert_eq!(name, made.name);
                    assert!(tables >= 1);
                }
                other => panic!("the server's export did not open: {other:?}"),
            }
            // somebody else's server writes a file of the same shape on the same day: red
            let theirs = ed25519_dalek::SigningKey::from_bytes(&[22; 32]);
            server_exports(&server_db, &copy, &plan, &theirs, day(3)).await;
            match proof().await {
                NodeExport::NotOpened { why, .. } => {
                    assert!(why.contains("none of our servers signed it"), "{why}");
                }
                other => panic!("a stranger's export was taken for a server's: {other:?}"),
            }
            server_exports(&server_db, &copy, &plan, &servers_key(), day(3)).await;
            // this computer's own timer exported on the 4th: its file is here and in the copy, and
            // is skipped - the server's of the 3rd is the one looked at
            let mine = "turso-trial-2026-11-04.azlb";
            let here = schedule_dir("trial");
            std::fs::create_dir_all(&here).unwrap();
            std::fs::write(here.join(mine), b"the operator's own export").unwrap();
            copy.put_bytes(
                &format!("backups/{mine}"),
                bytes::Bytes::from_static(b"the operator's own export"),
            )
            .await
            .unwrap();
            match proof().await {
                NodeExport::Opened { name, .. } => assert_eq!(name, made.name),
                other => panic!("the operator's own export was taken for a server's: {other:?}"),
            }
            // a server exports on the 5th to a set this key is not in: red, and it says why
            let stranger = age::x25519::Identity::generate().to_public().to_string();
            let wrong = plan_with(&node_toml(vec![stranger]), days, None).unwrap();
            let bad = server_exports(&server_db, &copy, &wrong, &servers_key(), day(5)).await;
            match proof().await {
                NodeExport::NotOpened { name, why } => {
                    assert_eq!(name, bad.name);
                    assert!(why.contains("age"), "{why}");
                }
                other => panic!("an export this key cannot open was taken for open: {other:?}"),
            }
            // a key that cannot be read is no verdict on the file
            store.lock_up(true);
            assert!(
                matches!(proof().await, NodeExport::Unread { .. }),
                "a locked keychain is not a red row"
            );
            store.lock_up(false);
            // a local file of an export's name that cannot be read cannot be told from the
            // operator's own: not looked at, never "not ours"
            let poisoned = "turso-trial-2026-11-06.azlb";
            std::fs::create_dir_all(here.join(poisoned)).unwrap();
            copy.put_bytes(
                &format!("backups/{poisoned}"),
                bytes::Bytes::from_static(b"whoever made it"),
            )
            .await
            .unwrap();
            match proof().await {
                NodeExport::Unread { why } => assert!(why.contains(poisoned), "{why}"),
                other => panic!("an unreadable local file was taken for not ours: {other:?}"),
            }
        },
    );
}

// ---- the operator's own export is read back (REVIEW28 C1-7) -------------------------------------

/// C1-7: the packed export is opened before it is encrypted - decoded and loaded into a database,
/// every table read back - so an encoder, size or format fault is found on the day it is made.
#[test]
fn c1_7_a_packed_export_that_does_not_load_whole_is_refused_before_anything_is_written() {
    let good = encode(&export()).unwrap();
    loads_whole(&good).expect("a whole export loads");
    // bytes that are no export
    let e = loads_whole(b"not an export at all").expect_err("does not decode");
    assert!(format!("{e:#}").contains("does not decode"), "{e:#}");
    assert!(format!("{e:#}").contains("nothing was written"), "{e:#}");
    // an export whose recorded digest is not its rows' (an encoder that dropped or changed a row)
    let mut bent = export();
    bent.tables[0].blake3 = "0000".repeat(16);
    let e = loads_whole(&encode(&bent).unwrap()).expect_err("a table that does not read back");
    let said = format!("{e:#}");
    assert!(
        said.contains("release_blobs") && said.contains("nothing was written"),
        "{said}"
    );
}

/// C1-7: the copy is read back before an older export is deleted: nothing there, another size and
/// other bytes each stop the prune, and the error says which.
#[test]
fn c1_7_the_copy_is_read_back_before_an_older_export_is_deleted() {
    use super::super::offsite::read_back_whole;
    let sent = b"the whole export".to_vec();
    let sha = azinit::util::sha256_hex(&sent);
    let at = "backups/turso-trial-2026-11-06.azlb";
    read_back_whole(at, sent.len(), &sha, Some(&sent)).expect("the same bytes");
    let none = read_back_whole(at, sent.len(), &sha, None).unwrap_err();
    assert!(
        format!("{none:#}").contains("nothing under that name"),
        "{none:#}"
    );
    let short = read_back_whole(at, sent.len(), &sha, Some(&sent[..5])).unwrap_err();
    assert!(
        format!("{short:#}").contains("reads back as 5"),
        "{short:#}"
    );
    let mut other = sent.clone();
    other[3] ^= 1;
    let rot = read_back_whole(at, sent.len(), &sha, Some(&other)).unwrap_err();
    assert!(format!("{rot:#}").contains("other bytes"), "{rot:#}");
    assert!(
        format!("{rot:#}").contains("no older export was deleted"),
        "{rot:#}"
    );
}

/// C1-7, through the real upload: an honest copy reads back and the expired exports go; the
/// export that was put there stays.
#[tokio::test]
async fn c1_7_an_upload_the_copy_reads_back_prunes_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let (_cfg, copy) = copy_with_parts(dir.path()).await;
    let old = "turso-trial-2026-08-01.azlb";
    copy.put_bytes(&format!("backups/{old}"), bytes::Bytes::from_static(b"old"))
        .await
        .unwrap();
    let now = azlin_proto::time::days_from_civil(2026, 10, 29) * 86_400 + 4000;
    let (at, gone) = super::super::offsite::put_export(
        &copy,
        "trial",
        "turso-trial-2026-10-29.azlb",
        b"the whole export".to_vec(),
        now,
        azlin_proto::units::Days::new(30),
    )
    .await
    .unwrap();
    assert_eq!(at, "backups/turso-trial-2026-10-29.azlb");
    assert!(gone.contains(&old.to_string()), "{gone:?}");
    let names = copy.list("backups/").await.unwrap();
    assert!(names.contains(&"turso-trial-2026-10-29.azlb".to_string()));
    assert!(!names.contains(&old.to_string()));
}

// ---- a backup is data, not a program (N815, H9) -------------------------------------------------

/// The file once carried the statements that made its tables, and the drill and the restore ran
/// them: a backup that somebody wrote in the off-site copy ran his SQL on the operator's computer
/// (`attach database` wrote a file there). A file names tables and columns of this program, or it is
/// refused before anything runs.
#[test]
fn a_backup_with_a_table_or_a_column_of_somebody_else_is_refused() {
    let mut strange = export();
    strange.tables[0].name = "evil\"; attach database 'x.db' as x; --".into();
    let e = loadable(strange).expect_err("a table that is none of ours");
    assert_eq!(super::super::out::kind_of(&e), super::super::out::REFUSED);
    assert!(format!("{e:#}").contains("not one of our tables"), "{e:#}");
    let mut strange = export();
    strange.tables[0].cols[0] = "version) values(1); drop table drives; --".into();
    let e = loadable(strange).expect_err("a column that is none of ours");
    assert!(format!("{e:#}").contains("does not have"), "{e:#}");
    let mut short = export();
    short.tables[0].rows[0].pop();
    assert!(loadable(short).is_err(), "a row with a value too few");
}

/// Whatever statement the database in memory is given, it opens no file.
#[test]
fn the_database_of_a_drill_attaches_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("planted.db");
    let db = own_database(azlin_proto::schema::all()).unwrap();
    let attach = format!("attach database '{}' as planted", file.display());
    assert!(db.execute_batch(&attach).is_err());
    assert!(!file.exists(), "a file was made");
}

/// A backup that nobody signed, and one that was changed after it was signed.
#[test]
fn a_backup_whose_signature_is_missing_or_wrong_does_not_open() {
    let packed = encode(&export()).unwrap();
    assert!(open(&packed).is_err(), "without a signature");
    let good = azlin_proto::backup::sign(&packed, &servers_key());
    assert_eq!(
        open(&good).expect("signed").maker,
        azlin_proto::b64(servers_key().verifying_key().as_bytes())
    );
    let mut bent = good.clone();
    let last = bent.len() - 1;
    bent[last] ^= 1;
    assert!(open(&bent).is_err(), "changed after the signature");
}

/// A restore takes a backup of this computer. One that a server made needs the server's key named.
#[test]
fn a_restore_asks_who_made_the_backup() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |_ctl| async move {
        let file = azlin_proto::backup::sign(&encode(&export()).unwrap(), &servers_key());
        let opened = || open(&file).expect("signed");
        let maker = super::super::audit::key_id(&opened().maker);
        let e = opened()
            .for_restore(None)
            .expect_err("a key this computer does not know");
        assert!(format!("{e:#}").contains(&maker), "{e:#}");
        assert!(opened().for_restore(Some("another key")).is_err());
        assert!(opened().for_restore(Some(&maker)).is_ok());
    });
}

/// The table of servers with one row: n1, whose public key is `key`.
fn one_server(key: &str) -> TableDump {
    let cols = ["id", "name", "sign_pubkey"].map(String::from).to_vec();
    let row = vec![
        Value::Integer(1),
        Value::Text("n1".into()),
        Value::Text(key.into()),
    ];
    TableDump::new("nodes", cols, &[row])
}

/// What a person reads before he restores a backup of a server: the short name of the key, and the
/// name that the backup gives the server, with the word that nothing proves it (signed_tests has the
/// backup of a server of ours). AzCtl's window shows the text, so no command is in it. A backup of
/// this computer asks nothing.
#[test]
fn the_question_before_a_restore_names_the_server_that_made_the_backup() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |_ctl| async move {
        let key = azlin_proto::b64(servers_key().verifying_key().as_bytes());
        let mut e = export();
        e.tables.push(one_server(&key));
        let packed = encode(&e).unwrap();
        let maker_of = |file: &[u8]| {
            open(file)
                .expect("signed")
                .other_maker()
                .expect("the keychain is read")
        };
        let other = maker_of(&azlin_proto::backup::sign(&packed, &servers_key()))
            .expect("a server made it");
        assert_eq!(other.key, super::super::audit::key_id(&key));
        let said = other.to_string();
        assert!(said.contains("to a server n1, but no token master"), "{said}");
        assert!(said.contains(&other.key), "{said}");
        assert!(!said.contains('`'), "{said}");
        let own = signed(&e.env, &packed).expect("signed by this computer");
        assert_eq!(maker_of(&own), None);
    });
}

/// The rows of servers are checked with the token master when they are written. A computer that has
/// none is told so before the first table is made: the restore wrote everything and ended with an
/// error, and the next try found a database in use.
#[test]
fn a_restore_without_the_token_master_ends_before_the_first_write() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let mut e = export();
        e.tables.push(one_server("a key"));
        let e = restore_recorded(&ctl, &e, false, "x")
            .await
            .expect_err("no token master here");
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::NOT_CONFIGURED,
            "{e:#}"
        );
        // the window leaves out quoted commands: the sentence says what to do without one
        let said = format!("{e:#}");
        assert!(said.contains("copy `trial/token-master`"), "{said}");
        assert!(!said.contains("`azctl"), "{said}");
        let tables = ctl
            .client
            .query(
                "select count(*) as n from sqlite_master where type = 'table'",
                vec![],
            )
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"));
        assert_eq!(tables, Some(0), "a table was made");
    });
}
