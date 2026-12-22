use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use super::{
    Counts, ADDRESS_FACTOR, MAX_COUNTED, WINDOW_MS, visitor_rules,
    backend, store, resultcache,
    audit::{self, AuditEvent, AuditLog, Decision},
    backend::{parse_backend_url, BackendConfig, BackendKind, BindValue, Column, QueryResult, RelayError, SqlBackend, TlsMode},
    libsql::LibSqlBackend,
    mysql::{native_scramble, sha1_digest, MySqlBackend},
    store::{approve_statement, disable_statement, enable_statement, list_statements, load_allowlist, load_config, parse_entries, push_statements, relay_config_summary, save_config, secret_read, secret_write, BrowserAccess, RelayConfig, WritePolicy},
    PackageLimits, Relay, RelayRequest, VisitorClaims,
};
use crate::sqlgate::{
    allowlist::{Allowlist, Entry, Kind, Rule},
    classify::hard_rule,
    resultcache::Tables,
    normalize::{normalize, Dialect, Limits as NormLimits, Value as SqlValue},
};

const TEST_SITE_KEY: &[u8] = b"0123456789abcdef0123456789abcdef";

static TEMP_SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> TempDir {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("azl-relay-{label}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct MockBackend {
    calls: Mutex<Vec<(String, Vec<BindValue>)>>,
    delay: Duration,
    result: QueryResult,
}

impl MockBackend {
    fn new(result: QueryResult) -> Arc<MockBackend> {
        Arc::new(MockBackend { calls: Mutex::new(Vec::new()), delay: Duration::ZERO, result })
    }

    fn with_delay(result: QueryResult, delay: Duration) -> Arc<MockBackend> {
        Arc::new(MockBackend { calls: Mutex::new(Vec::new()), delay, result })
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn last_call(&self) -> Option<(String, Vec<BindValue>)> {
        self.calls.lock().unwrap().last().cloned()
    }
}

impl SqlBackend for MockBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Mock
    }

    fn check(&self) -> Result<(), RelayError> {
        Ok(())
    }

    fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
        Ok(())
    }

    fn execute(&self, sql: &str, args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
        self.calls.lock().unwrap().push((sql.to_string(), args.to_vec()));
        if !self.delay.is_zero() {
            thread::sleep(self.delay);
        }
        Ok(self.result.clone())
    }
}

fn make_entry(sql: &str, name: &str, rules: Option<Vec<Rule>>) -> Entry {
    let norm = normalize(sql, Dialect::default(), NormLimits::default()).unwrap();
    let mut entry = Entry::from_source(&norm, name, "main", "test", TEST_SITE_KEY).unwrap();
    if let Some(r) = rules {
        entry.rules = r;
    }
    entry
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn mysql_sha1_matches_rfc3174_vectors() {
    assert_eq!(to_hex(&sha1_digest(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(to_hex(&sha1_digest(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(
        to_hex(&sha1_digest(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );
}

#[test]
fn parse_backend_url_redacts_secrets_and_validates_schemes() {
    let lib = parse_backend_url("libsql://example.turso.io/v2/pipeline", Some(Zeroizing::new("secret-tok".into())), None).unwrap();
    let dbg = format!("{lib:?}");
    assert!(!dbg.contains("secret-tok"), "token must never appear in Debug: {dbg}");
    assert!(matches!(lib, BackendConfig::LibSql { ref url, allow_private: false, .. } if url == "https://example.turso.io"));

    let my = parse_backend_url("mysql://wp_user:s3cr3t%21@127.0.0.1:3307/wp?ssl-mode=disabled", None, None).unwrap();
    let mdbg = format!("{my:?}");
    assert!(!mdbg.contains("s3cr3t"), "password must never appear in Debug: {mdbg}");
    assert!(matches!(my, BackendConfig::MySql { ref host, port: 3307, ref user, ref database, tls: TlsMode::Disabled, .. } if host == "127.0.0.1" && user == "wp_user" && database.as_deref() == Some("wp")));

    assert!(MySqlBackend::connect("db.example.org", 3306, "u", Zeroizing::new("p".into()), None, &TlsMode::Disabled, Duration::from_secs(1)).unwrap_err().to_string().contains("plaintext"), "TLS is never off for another machine by accident");
    let err = parse_backend_url("http://remote.example.org:8080", None, None).unwrap_err();
    assert!(matches!(err, RelayError::BadConfig(_)));
    let err = parse_backend_url("postgres://u:pw@db.example.org/app", None, None).unwrap_err();
    assert!(!err.to_string().contains("pw"), "error must not leak password");
}

#[test]
fn libsql_mock_http_executes_parameterized_args_and_maps_types() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::<(String, Json)>::new()));
    let cap_srv = Arc::clone(&captured);

    let handle = thread::spawn(move || {
        for stream_res in listener.incoming().take(2) {
            let mut stream = stream_res.unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut auth_header = String::new();
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    return;
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.eq_ignore_ascii_case("authorization") {
                        auth_header = v.trim().to_string();
                    } else if k.eq_ignore_ascii_case("content-length") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            let mut body = vec![0u8; content_len];
            reader.read_exact(&mut body).unwrap();
            let req_json: Json = serde_json::from_slice(&body).unwrap();
            cap_srv.lock().unwrap().push((auth_header.clone(), req_json));

            let (status, resp_body) = if auth_header == "Bearer good-token" {
                (
                    "200 OK",
                    json!({
                        "results": [{
                            "type": "ok",
                            "response": {
                                "type": "execute",
                                "result": {
                                    "cols": [
                                        { "name": "id", "decltype": "INTEGER" },
                                        { "name": "score", "decltype": "REAL" },
                                        { "name": "name", "decltype": "TEXT" },
                                        { "name": "raw", "decltype": "BLOB" },
                                        { "name": "opt", "decltype": "TEXT" }
                                    ],
                                    "rows": [
                                        [
                                            { "type": "integer", "value": "7" },
                                            { "type": "float", "value": 3.5 },
                                            { "type": "text", "value": "alice" },
                                            { "type": "blob", "base64": "AQID" },
                                            { "type": "null" }
                                        ],
                                        [
                                            { "type": "integer", "value": "8" },
                                            { "type": "float", "value": 4.5 },
                                            { "type": "text", "value": "bob" },
                                            { "type": "blob", "base64": "BAU=" },
                                            { "type": "null" }
                                        ]
                                    ],
                                    "affected_row_count": 0
                                }
                            }
                        }]
                    })
                    .to_string(),
                )
            } else {
                ("401 Unauthorized", "{}".to_string())
            };
            let wire = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}", resp_body.len());
            stream.write_all(wire.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });

    let url = format!("http://{addr}");
    let client = LibSqlBackend::connect(&url, Some(Zeroizing::new("good-token".into())), true, Duration::from_secs(5)).unwrap();
    let res = client
        .execute(
            "SELECT * FROM users WHERE id = ? AND note = ?",
            &[BindValue::Int(7), BindValue::Text("a' OR 1=1 --".into())],
            1,
        )
        .unwrap();
    assert_eq!(res.columns.len(), 5);
    assert_eq!(res.rows.len(), 1);
    assert!(res.truncated);
    assert_eq!(res.rows[0], vec![BindValue::Int(7), BindValue::Float(3.5), BindValue::Text("alice".into()), BindValue::Blob(vec![1, 2, 3]), BindValue::Null]);

    let bad = LibSqlBackend::connect(&url, Some(Zeroizing::new("wrong-token".into())), true, Duration::from_secs(5)).unwrap();
    assert!(matches!(bad.check(), Err(RelayError::Auth(_))));

    handle.join().unwrap();
    let seen = captured.lock().unwrap();
    assert_eq!(seen[0].0, "Bearer good-token");
    assert_eq!(seen[0].1["requests"][0]["stmt"]["sql"], "SELECT * FROM users WHERE id = ? AND note = ?");
    assert_eq!(seen[0].1["requests"][0]["stmt"]["args"][0], json!({ "type": "integer", "value": "7" }));
    assert_eq!(seen[0].1["requests"][0]["stmt"]["args"][1], json!({ "type": "text", "value": "a' OR 1=1 --" }));
}

fn srv_write_pkt(stream: &mut TcpStream, seq: u8, payload: &[u8]) {
    let len = payload.len();
    let hdr = [(len & 0xFF) as u8, ((len >> 8) & 0xFF) as u8, ((len >> 16) & 0xFF) as u8, seq];
    stream.write_all(&hdr).unwrap();
    stream.write_all(payload).unwrap();
    stream.flush().unwrap();
}

fn srv_read_pkt(stream: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut hdr = [0u8; 4];
    stream.read_exact(&mut hdr).unwrap();
    let len = usize::from(hdr[0]) | (usize::from(hdr[1]) << 8) | (usize::from(hdr[2]) << 16);
    let mut body = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut body).unwrap();
    }
    (hdr[3], body)
}

fn srv_col_def(name: &str, col_type: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for field in [b"def".as_slice(), b"db".as_slice(), b"t".as_slice(), b"t".as_slice(), name.as_bytes(), name.as_bytes()] {
        out.push(field.len() as u8);
        out.extend_from_slice(field);
    }
    out.push(0x0C); // filler len
    out.extend_from_slice(&45u16.to_le_bytes()); // charset
    out.extend_from_slice(&128u32.to_le_bytes()); // col length
    out.push(col_type);
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.push(0); // decimals
    out.extend_from_slice(&[0, 0]); // filler
    out
}

#[test]
fn mysql_mock_v10_native_password_com_query_and_prepared_execute() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let salt: [u8; 20] = *b"12345678abcdefghijkl";
    let expected_pw = b"testpass";

    let server = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));

        // Handshake v10 packet (CLIENT_PROTOCOL_41 | CLIENT_SECURE_CONNECTION | CLIENT_PLUGIN_AUTH)
        let caps: u32 = (1 << 9) | (1 << 15) | (1 << 19);
        let mut hs = Vec::new();
        hs.push(10); // protocol v10
        hs.extend_from_slice(b"8.0.36-mock\0");
        hs.extend_from_slice(&1u32.to_le_bytes());
        hs.extend_from_slice(&salt[..8]);
        hs.push(0); // filler
        hs.extend_from_slice(&(caps as u16).to_le_bytes());
        hs.push(45); // utf8mb4
        hs.extend_from_slice(&2u16.to_le_bytes());
        hs.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
        hs.push(21); // auth plugin data len
        hs.extend_from_slice(&[0u8; 10]);
        hs.extend_from_slice(&salt[8..20]);
        hs.push(0);
        hs.extend_from_slice(b"mysql_native_password\0");
        srv_write_pkt(&mut sock, 0, &hs);

        // Read HandshakeResponse41
        let (seq, resp) = srv_read_pkt(&mut sock);
        assert_eq!(seq, 1);
        let mut p = 32; // caps(4)+max_pkt(4)+charset(1)+reserved(23)
        let nul = resp[p..].iter().position(|b| *b == 0).unwrap();
        assert_eq!(&resp[p..p + nul], b"app");
        p += nul + 1;
        let auth_len = resp[p] as usize;
        p += 1;
        let auth_got = &resp[p..p + auth_len];
        assert_eq!(auth_got, native_scramble(expected_pw, &salt).as_slice());
        // Send OK
        srv_write_pkt(&mut sock, 2, &[0x00, 0, 0, 2, 0, 0, 0]);

        // 1) COM_PING
        let (_, ping) = srv_read_pkt(&mut sock);
        assert_eq!(ping, [0x0E]);
        srv_write_pkt(&mut sock, 1, &[0x00, 0, 0, 2, 0, 0, 0]);

        // 2) COM_QUERY -> text resultset (2 columns: id, name)
        let (_, qry) = srv_read_pkt(&mut sock);
        assert_eq!(qry[0], 0x03);
        assert_eq!(&qry[1..], b"SELECT id, name FROM t");
        srv_write_pkt(&mut sock, 1, &[2]); // 2 columns
        srv_write_pkt(&mut sock, 2, &srv_col_def("id", 0x03)); // LONG
        srv_write_pkt(&mut sock, 3, &srv_col_def("name", 0xFD)); // VAR_STRING
        srv_write_pkt(&mut sock, 4, &[0xFE, 0, 0, 2, 0]); // EOF
        let mut row = Vec::new();
        row.extend_from_slice(b"\x0242");
        row.extend_from_slice(b"\x05alice");
        srv_write_pkt(&mut sock, 5, &row);
        srv_write_pkt(&mut sock, 6, &[0xFE, 0, 0, 2, 0]); // EOF

        // 3) COM_STMT_PREPARE
        let (_, prep) = srv_read_pkt(&mut sock);
        assert_eq!(prep[0], 0x16);
        let mut prep_ok = vec![0x00];
        prep_ok.extend_from_slice(&99u32.to_le_bytes()); // stmt_id
        prep_ok.extend_from_slice(&2u16.to_le_bytes()); // num_columns
        prep_ok.extend_from_slice(&2u16.to_le_bytes()); // num_params
        prep_ok.push(0); // filler
        prep_ok.extend_from_slice(&0u16.to_le_bytes()); // warnings
        srv_write_pkt(&mut sock, 1, &prep_ok);
        srv_write_pkt(&mut sock, 2, &srv_col_def("?", 0x08));
        srv_write_pkt(&mut sock, 3, &srv_col_def("?", 0xFD));
        srv_write_pkt(&mut sock, 4, &[0xFE, 0, 0, 2, 0]);
        srv_write_pkt(&mut sock, 5, &srv_col_def("id", 0x08));
        srv_write_pkt(&mut sock, 6, &srv_col_def("note", 0xFD));
        srv_write_pkt(&mut sock, 7, &[0xFE, 0, 0, 2, 0]);

        // 4) COM_STMT_EXECUTE -> binary row (id=7, note=NULL)
        let (_, exec) = srv_read_pkt(&mut sock);
        assert_eq!(exec[0], 0x17);
        assert_eq!(&exec[1..5], &99u32.to_le_bytes());
        srv_write_pkt(&mut sock, 1, &[2]);
        srv_write_pkt(&mut sock, 2, &srv_col_def("id", 0x08));
        srv_write_pkt(&mut sock, 3, &srv_col_def("note", 0xFD));
        srv_write_pkt(&mut sock, 4, &[0xFE, 0, 0, 2, 0]);
        // Binary row: 0x00, null bitmap ((2+7+2)/8 = 1 byte -> bit 3 set for col 1), int64 LE 7
        let mut brow = vec![0x00, 1 << (1 + 2)];
        brow.extend_from_slice(&7i64.to_le_bytes());
        srv_write_pkt(&mut sock, 5, &brow);
        srv_write_pkt(&mut sock, 6, &[0xFE, 0, 0, 2, 0]);

        // 5) COM_STMT_CLOSE
        let (_, close_pkt) = srv_read_pkt(&mut sock);
        assert_eq!(close_pkt[0], 0x19);
        assert_eq!(&close_pkt[1..5], &99u32.to_le_bytes());

        // 6) COM_QUIT
        let (_, quit) = srv_read_pkt(&mut sock);
        assert_eq!(quit, [0x01]);
    });

    let client = MySqlBackend::connect("127.0.0.1", addr.port(), "app", Zeroizing::new("testpass".into()), Some("mydb"), &TlsMode::Disabled, Duration::from_secs(5)).unwrap();
    client.check().unwrap();
    let qres = client.execute("SELECT id, name FROM t", &[], 100).unwrap();
    assert_eq!(qres.rows, vec![vec![BindValue::Int(42), BindValue::Text("alice".into())]]);
    let pres = client.execute("SELECT id, note FROM t WHERE id = ? AND tag = ?", &[BindValue::Int(7), BindValue::Text("hi".into())], 100).unwrap();
    assert_eq!(pres.rows, vec![vec![BindValue::Int(7), BindValue::Null]]);
    drop(client);
    server.join().unwrap();
}

#[test]
fn audit_chain_verifies_detects_tamper_rotates_and_exports_json_csv() {
    let dir = TempDir::new("audit");
    let path = dir.path().join("audit.jsonl");
    let log = AuditLog::open(&path, 10_000, 3).unwrap();
    let ev = |stmt: &str, reason: &str, rows: u64| AuditEvent {
        site: "example.test".into(),
        alias: "main".into(),
        stmt: stmt.into(),
        kind: "read".into(),
        decision: Decision::Allow,
        reason: reason.into(),
        count: 1,
        rows,
    };
    log.append(&ev("h1", "AZ_OK", 2), 100).unwrap();
    log.append(&ev("h2", "=SUM(A1:A2)", 3), 101).unwrap();
    log.append(&ev("h3", "AZ_OK", 4), 102).unwrap();

    let rep = audit::verify(&path).unwrap();
    assert_eq!((rep.entries, rep.first_seq, rep.last_seq), (3, 1, 3));

    // JSON and CSV export (including formula injection neutralization).
    let json_text = audit::export_json(&path, None).unwrap();
    let parsed: Json = serde_json::from_str(&json_text).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 3);
    let csv = audit::export_csv(&path, None).unwrap();
    assert!(csv.contains("\"'=SUM(A1:A2)\""), "formula cell must be neutralized: {csv}");

    let original = fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = original.lines().collect();

    // Tamper 1: edited byte
    let tampered = dir.path().join("tampered1.jsonl");
    fs::write(&tampered, original.replace("\"rows\":3", "\"rows\":9")).unwrap();
    assert!(audit::verify(&tampered).is_err());

    // Tamper 2: deleted middle line
    let deleted_mid = dir.path().join("tampered2.jsonl");
    fs::write(&deleted_mid, format!("{}\n{}\n", lines[0], lines[2])).unwrap();
    assert!(audit::verify(&deleted_mid).is_err());

    // Tamper 3: deleted first line
    let deleted_first = dir.path().join("tampered3.jsonl");
    fs::write(&deleted_first, format!("{}\n{}\n", lines[1], lines[2])).unwrap();
    assert!(audit::verify(&deleted_first).is_err());

    // Tamper 4: swapped lines
    let swapped = dir.path().join("tampered4.jsonl");
    fs::write(&swapped, format!("{}\n{}\n{}\n", lines[1], lines[0], lines[2])).unwrap();
    assert!(audit::verify(&swapped).is_err());

    // Rotation preserves chain continuity.
    let rot_path = dir.path().join("rot.jsonl");
    let rot = AuditLog::open(&rot_path, 400, 3).unwrap();
    let r1 = rot.append(&ev("a1", "AZ_OK", 1), 1).unwrap();
    let r2 = rot.append(&ev("a2", "AZ_OK", 2), 2).unwrap();
    assert_eq!(r2.prev_hash, r1.hash);
    assert!(dir.path().join("rot.jsonl.1").exists());
    let rep1 = audit::verify(&dir.path().join("rot.jsonl.1")).unwrap();
    let rep2 = audit::verify_from(&rot_path, rep1.last_seq + 1, &rep1.head_hash).unwrap();
    assert_eq!(rep2.head_hash, r2.hash);
}

/// A relay of one approved statement for each `(sql, rules)`, on `backend`.
fn relay_of(statements: &[(&str, Option<Vec<Rule>>)], backend: Arc<dyn SqlBackend>, change: impl FnOnce(&mut RelayConfig), audit: Option<Arc<AuditLog>>) -> (Relay, Vec<Entry>) {
    let mut list = Allowlist::new(false, 100);
    let entries: Vec<Entry> = statements.iter().enumerate().map(|(n, (sql, rules))| make_entry(sql, &format!("s{n}"), rules.clone())).collect();
    for entry in &entries {
        list.insert(entry.clone()).unwrap();
    }
    let mut cfg = RelayConfig { site: "shop.test".into(), stmts_per_10s: 1_000, ..RelayConfig::default() };
    change(&mut cfg);
    (Relay::new(cfg, list, backend, audit), entries)
}

fn ask(relay: &Relay, handle: &str, args: Json, visitor: &VisitorClaims) -> (u16, Json) {
    let answer = relay.handle_http(json!({ "handle": handle, "args": args }).to_string().as_bytes(), visitor);
    (answer.status, serde_json::from_slice(&answer.body).unwrap())
}

fn column(name: &str, org_name: &str) -> Column {
    Column { name: name.into(), org_name: org_name.into(), sql_type: "INT".into() }
}

fn one_row() -> QueryResult {
    QueryResult { columns: vec![column("id", "id")], rows: vec![vec![BindValue::Int(10)]], affected: 0, last_insert_id: None, truncated: false, found: None }
}

fn visitor(token: &str) -> VisitorClaims {
    VisitorClaims { token: token.as_bytes().to_vec(), ..VisitorClaims::default() }
}

#[test]
fn a_visitor_runs_approved_statements_only_with_the_values_of_the_token() {
    let dir = TempDir::new("pipeline");
    let audit_path = dir.path().join("audit.jsonl");
    let audit = Arc::new(AuditLog::open(&audit_path, 1024 * 1024, 2).unwrap());
    let backend = MockBackend::new(QueryResult {
        columns: vec![column("id", "id"), column("password", "password"), column("p", "api_key")],
        rows: vec![vec![BindValue::Int(1), BindValue::Text("secret1".into()), BindValue::Text("key1".into())], vec![BindValue::Int(2), BindValue::Text("secret2".into()), BindValue::Text("key2".into())]],
        ..one_row()
    });
    let rules = Some(vec![Rule::Set("user.id".into()), Rule::Check("user.role".into())]);
    let (relay, entries) = relay_of(&[("SELECT id, password, api_key AS p FROM orders WHERE user_id = ? AND role = ?", rules)], Arc::clone(&backend) as Arc<dyn SqlBackend>, |cfg| cfg.row_cap = 1, Some(audit));
    let handle = entries[0].handle.as_str();
    let mut buyer = visitor("tok-a");
    buyer.claims.insert("user.id".into(), SqlValue::Int(7));
    buyer.claims.insert("user.role".into(), SqlValue::Bytes(b"buyer".to_vec()));

    for text in [r#"{"sql":"SELECT password FROM orders"}"#, r#"{"sql":"SELECT 1","handle":"abc"}"#] {
        let refused = relay.handle_http(text.as_bytes(), &buyer);
        assert_eq!(refused.status, 403);
        assert!(String::from_utf8_lossy(&refused.body).contains("AZ_DENIED_TEXT"));
    }
    assert_eq!(ask(&relay, "0123456789ab", json!([]), &buyer).0, 403, "a handle that nobody approved");
    assert_eq!(ask(&relay, "x) ; DROP TABLE t; --", json!([]), &buyer).0, 400);
    assert_eq!(ask(&relay, handle, json!([999, "admin"]), &buyer).0, 403, "another role than the one of the token");
    assert_eq!(ask(&relay, handle, json!([999, "buyer"]), &VisitorClaims::anonymous()).0, 403, "a visitor without claims");
    assert_eq!(backend.call_count(), 0);

    let (status, answer) = ask(&relay, handle, json!([999, "buyer"]), &buyer);
    assert_eq!((status, &answer["rows"], &answer["truncated"]), (200, &json!([[1]]), &json!(true)), "one row, and no secret column under any name");
    assert_eq!(answer["columns"], json!([{ "name": "id", "type": "INT" }]));
    assert_eq!(backend.last_call().unwrap().1, vec![BindValue::Text("7".into()), BindValue::Text("buyer".into())], "the id is the one of the token");

    // Disabled, or in no version that visitors are shown: refused at once.
    relay.set_offered(Some(std::collections::HashSet::new()));
    assert_eq!(ask(&relay, handle, json!([999, "buyer"]), &buyer).0, 403);
    relay.set_offered(Some([handle.to_string()].into()));
    assert_eq!(ask(&relay, handle, json!([999, "buyer"]), &buyer).0, 200);
    relay.set_allowlist(Allowlist::new(false, 10));
    assert_eq!(ask(&relay, handle, json!([999, "buyer"]), &buyer).0, 403);

    drop(relay);
    let log = fs::read_to_string(&audit_path).unwrap();
    assert!(log.contains(&entries[0].id) && !log.contains("SELECT") && !log.contains("secret1"), "{log}");
    assert!(audit::verify_all(&audit_path).is_ok());
}

/// Review rows 4 and 5: a token is no sign-in, and nothing writes that is not allowed to twice.
#[test]
fn a_write_needs_the_owners_yes_and_a_visitor_who_signed_in() {
    let backend = MockBackend::new(QueryResult::empty_ok(1, None));
    let write = [("UPDATE posts SET title = ? WHERE id = ?", None)];
    let body = json!(["new", 1]);
    let try_as = |browser: BrowserAccess, who: WritePolicy, visitor: &VisitorClaims| {
        let (relay, entries) = relay_of(&write, Arc::clone(&backend) as Arc<dyn SqlBackend>, |cfg| (cfg.browser, cfg.who_may_write) = (browser, who), None);
        ask(&relay, &entries[0].handle, body.clone(), visitor).0
    };
    let known = VisitorClaims { signed_in: true, ..visitor("known") };
    let writer = VisitorClaims { can_write: true, ..known.clone() };
    assert_eq!(try_as(BrowserAccess::Read, WritePolicy::Any, &writer), 403, "a browser reads only, unless the owner says otherwise");
    assert_eq!(try_as(BrowserAccess::Off, WritePolicy::Any, &writer), 403);
    assert_eq!(try_as(BrowserAccess::Write, WritePolicy::ReadOnly, &writer), 403);
    assert_eq!(try_as(BrowserAccess::Write, WritePolicy::Authenticated, &visitor("some token")), 403, "a token alone is no sign-in");
    assert_eq!(try_as(BrowserAccess::Write, WritePolicy::Claim, &known), 403);
    assert_eq!(try_as(BrowserAccess::Write, WritePolicy::Claim, &VisitorClaims { can_write: true, ..visitor("x") }), 403);
    assert_eq!(backend.call_count(), 0);
    assert_eq!(try_as(BrowserAccess::Write, WritePolicy::Authenticated, &known), 200);
    assert_eq!(try_as(BrowserAccess::Write, WritePolicy::Claim, &writer), 200);
    assert!(visitor_rules(&RelayConfig::default()).read_only, "the database itself refuses a write of a visitor");
    // The claim of a site that reads its own users is there for everybody, and says no for some.
    let claiming = |value: SqlValue| {
        let mut who = known.clone();
        who.claims.insert(RelayConfig::default().write_claim, value);
        try_as(BrowserAccess::Write, WritePolicy::Claim, &who)
    };
    for no in [SqlValue::Int(0), SqlValue::Number("0.0".into()), SqlValue::Bytes(b"0".to_vec()), SqlValue::Bytes(b"False".to_vec()), SqlValue::Bytes(Vec::new())] {
        assert_eq!(claiming(no.clone()), 403, "{no:?}");
    }
    for yes in [SqlValue::Int(1), SqlValue::Bytes(b"editor".to_vec())] {
        assert_eq!(claiming(yes.clone()), 200, "{yes:?}");
    }
}

#[test]
fn an_answer_is_shared_when_it_holds_nothing_of_the_token_and_dropped_when_its_table_is_written() {
    let backend = MockBackend::new(one_row());
    let statements = [("SELECT id FROM posts WHERE slug = ?", None), ("SELECT id FROM orders WHERE user_id = ?", Some(vec![Rule::Set("user.id".to_string())]))];
    let (relay, entries) = relay_of(&statements, Arc::clone(&backend) as Arc<dyn SqlBackend>, |cfg| cfg.cache_ttl_s = 60, None);
    let mut people = [visitor("a"), visitor("b")];
    for (n, one) in people.iter_mut().enumerate() {
        one.claims.insert("user.id".into(), SqlValue::Int(n as i64));
    }
    let cached = |at: usize, who: &VisitorClaims| relay.execute(&RelayRequest { handle: entries[at].handle.clone(), args: vec![BindValue::Text("x".into())], alias: None }, who).unwrap().1;
    assert!(!cached(0, &people[0]) && cached(0, &people[0]) && cached(0, &people[1]), "a public answer is one for everybody");
    assert!(!cached(1, &people[0]) && cached(1, &people[0]) && !cached(1, &people[1]), "an answer for one visitor is his");
    relay.app_wrote("UPDATE `posts` SET title = 'x' WHERE ID = 1");
    assert!(!cached(0, &people[0]) && cached(1, &people[0]), "a write of the app drops the answers from its table");
}

/// Review row 19: a write that ends while a read is on its way.
#[test]
fn a_read_that_began_before_a_write_is_not_kept() {
    let mut cache = resultcache::Cache::new(resultcache::Settings { enabled: true, ttl_ms: 60_000, max_entries: 10, max_bytes: 1024, max_entry_bytes: 512 });
    let (a, b) = (resultcache::tables_of("SELECT * FROM a, b AS x WHERE a.id = x.id"), resultcache::tables_of("DELETE FROM b"));
    assert_eq!(a, Tables::Known(vec!["a".into(), "b".into()]), "both names of a list with a comma");
    let mark = cache.mark(&a);
    cache.write(&b);
    assert!(!cache.put_since(b"k", b"old", &a, mark, 0));
    let mark = cache.mark(&a);
    cache.write(&Tables::Known(vec!["c".into()]));
    assert!(cache.put_since(b"k", b"new", &a, mark, 0));
    cache.write(&Tables::Unknown);
    assert_eq!(cache.get(b"k", 1), resultcache::Lookup::Miss);
}

#[test]
fn a_full_queue_answers_503_and_a_visitor_over_his_limit_429_both_with_the_time_to_wait() {
    let backend = MockBackend::with_delay(QueryResult::empty_ok(0, None), Duration::from_millis(150));
    let (relay, entries) = relay_of(&[("SELECT id FROM items", None)], backend, |cfg| (cfg.max_running, cfg.max_read_queue, cfg.cache_enabled) = (1, 0, false), None);
    let (relay, handle) = (Arc::new(relay), entries[0].handle.clone());
    let first = thread::spawn({
        let (relay, handle) = (Arc::clone(&relay), handle.clone());
        move || ask(&relay, &handle, json!([]), &VisitorClaims::anonymous()).0
    });
    thread::sleep(Duration::from_millis(40));
    let busy = relay.handle_http(json!({ "handle": handle }).to_string().as_bytes(), &VisitorClaims::anonymous());
    assert_eq!(busy.status, 503);
    assert!(busy.headers.iter().any(|(name, _)| name == "Retry-After"));
    assert_eq!(first.join().unwrap(), 200);

    let (relay, entries) = relay_of(&[("SELECT id FROM items", None)], MockBackend::new(one_row()), |cfg| cfg.stmts_per_10s = 2, None);
    let codes: Vec<u16> = (0..3).map(|_| ask(&relay, &entries[0].handle, json!([]), &visitor("a")).0).collect();
    assert_eq!(codes, [200, 200, 429]);
    assert_eq!(ask(&relay, &entries[0].handle, json!([]), &visitor("b")).0, 200, "another visitor has his own limit");
    // A client that takes a new token for each request meets the limit of its address.
    let from = |n: u32| VisitorClaims { address: Some("192.0.2.9".parse().unwrap()), ..visitor(&format!("t{n}")) };
    let passed = (0..40).filter(|n| ask(&relay, &entries[0].handle, json!([]), &from(*n)).0 == 200).count();
    assert_eq!(passed, 2 * ADDRESS_FACTOR as usize);
    // Visitors without a token are told apart by their address: one count for all of them would let one stop the others.
    let nobody = |address: &str| VisitorClaims { address: Some(address.parse().unwrap()), ..VisitorClaims::anonymous() };
    let passed = |address: &str| (0..40).filter(|_| ask(&relay, &entries[0].handle, json!([]), &nobody(address)).0 == 200).count();
    assert_eq!((passed("192.0.2.10"), passed("192.0.2.11")), (2 * ADDRESS_FACTOR as usize, 2 * ADDRESS_FACTOR as usize));
}

/// Review row 27: whoever sends new names all the time fills no memory.
#[test]
fn the_counts_of_visitors_stay_under_their_cap() {
    let mut counts = Counts::default();
    for n in 0..(MAX_COUNTED as u32 + 5_000) {
        if let Some(key) = counts.enter(&n.to_le_bytes(), 1, 200, 4) {
            counts.leave(&key);
        }
    }
    assert!(counts.map.len() <= MAX_COUNTED + 1, "{}", counts.map.len());
    assert!(counts.enter(b"one more", 2, 200, 4).is_none(), "the newcomers share one count, and it is used up");
    assert!(counts.enter(b"one more", WINDOW_MS + 2, 200, 4).is_some(), "a window later there is room");
}

/// Review row 20.
#[test]
fn a_visitor_sees_the_number_of_a_database_error_and_nothing_of_its_text() {
    let error = RelayError::Backend("MySQL error 1062: Duplicate entry 'alice@example.com' for key 'users.email'".into());
    assert_eq!(error.visitor_text(), "MySQL error 1062");
    assert_eq!(RelayError::Auth("the database refuses the user".into()).visitor_text(), "the database does not answer");
    assert_eq!(RelayError::Io("10.0.0.5:3306: refused".into()).visitor_text(), "the database does not answer");
    assert_eq!(RelayError::Backend("libSQL error: no such table: users".into()).visitor_text(), "the database refused the statement");
}

/// Review row 5.
#[test]
fn the_kind_of_a_statement_is_what_it_does_and_not_its_first_word() {
    for (text, kind) in [
        ("WITH x AS (SELECT ?) DELETE FROM users WHERE id = ?", Kind::Write),
        ("with recursive x AS (SELECT ? UNION SELECT a FROM x) SELECT * FROM x", Kind::Read),
        ("WITH x AS (SELECT ?) `SELECT`", Kind::Write),
        ("SELECT id FROM t FOR UPDATE", Kind::Write),
        ("SELECT id INTO x FROM t", Kind::Write),
        ("SELECT id, (SELECT a FROM u FOR UPDATE) FROM t", Kind::Write),
        ("(SELECT id FROM t) UNION (SELECT id FROM u)", Kind::Read),
        ("SELECT a FROM t LOCK IN SHARE MODE", Kind::Write),
        ("SELECT NEXTVAL(s)", Kind::Write),
        ("EXPLAIN ANALYZE DELETE FROM t", Kind::Write),
        ("EXPLAIN SELECT a FROM t", Kind::Read),
        ("WITH a AS (SELECT ?), b(x) AS (SELECT ?) SELECT REPLACE(x, ?, ?) FROM b", Kind::Read),
        ("WITH a AS (SELECT ?), b(x) AS (SELECT ?) UPDATE t SET a = ?", Kind::Write),
        ("WITH éselect AS (SELECT ?) DELETE FROM users WHERE id = ?", Kind::Write),
        ("WITH select\u{a0} AS (SELECT ?) DELETE FROM users WHERE id = ?", Kind::Write),
        ("WITH [select] AS (SELECT ?) DELETE FROM users WHERE id = ?", Kind::Write),
        ("WITH \"SELECT\" AS (SELECT ?) DELETE FROM users WHERE id = ?", Kind::Write),
        ("ANALYZE DELETE FROM t", Kind::Write),
        ("SHOW TABLES", Kind::Read),
    ] {
        assert_eq!(Kind::guess(text), kind, "{text}");
    }
    let entry = make_entry("DELETE FROM users WHERE id = ?", "gone", None);
    let (manifest, text) = store::halves_of(&[entry], BackendKind::MySql);
    assert!(parse_entries(&manifest, &text, None).is_ok());
    assert!(parse_entries(&manifest.replace("\"write\"", "\"read\""), &text, None).unwrap_err().contains("called a read"));
    assert!(parse_entries(&manifest.replace("kind = \"write\"\n", ""), &text, None).unwrap_err().contains("no kind"));
}

/// Review row 14.
#[test]
fn a_hard_rule_is_not_walked_around_with_spaces_quotes_or_letter_case() {
    for text in [
        "SELECT * FROM mysql . user",
        "SELECT * FROM `mysql`.`user`",
        "select * from Mysql.user",
        "SELECT * FROM information_schema.tables",
        "SELECT * FROM sys.session",
        "CREATE OR REPLACE USER x",
        "CREATE OR REPLACE DEFINER = a AGGREGATE FUNCTION f",
        "CREATE ROLE r",
        "CREATE TRIGGER a BEFORE INSERT ON t",
        "TRUNCATE t",
        "RENAME TABLE a TO b",
        "SELECT a INTO OUTFILE ?",
        "SELECT load_file(?)",
        "SELECT Sleep (?)",
        "SHUTDOWN",
        "KILL ?",
        "LOAD XML INFILE ?",
        "START TRANSACTION",
        "LOCK TABLES t WRITE",
        "SELECT GET_LOCK(?, ?)",
        "CALL p(?)",
        // Built-in functions run in backticks too.
        "SELECT `load_file`(?)",
        "SELECT `sleep` (?)",
        "SELECT sys.`sleep`(?)",
        // What the next visitor of the same connection would find, and what the one before left there.
        "INSERT INTO items VALUES (LAST_INSERT_ID(), ?)",
        "SELECT FOUND_ROWS()",
        "SELECT ROW_COUNT()",
        "SELECT last_insert_rowid()",
        "CREATE TEMPORARY TABLE orders (id INT)",
        "CREATE TEMP TABLE orders (id INT)",
        "SAVEPOINT a",
        "USE other",
        "RESTART",
        "PRAGMA writable_schema",
        "ATTACH DATABASE ? AS b",
        "SELECT sql FROM sqlite_master",
        "SELECT sql FROM main.sqlite_schema",
        // Values of the statement before, and of the ones that run (security review of 978f180c9f, row 6).
        "SHOW WARNINGS",
        "SHOW COUNT(*) ERRORS",
        "SHOW ERRORS LIMIT ?",
        "SHOW FULL PROCESSLIST",
        "SHOW PROFILES",
        "SHOW GRANTS",
        "SHOW VARIABLES",
        "SHOW CREATE USER x",
        "SHOW ENGINE INNODB STATUS",
        "SHOW EXPLAIN FOR ?",
        "SHOW TABLES FROM mysql",
        "SHOW COLUMNS FROM `user` FROM `mysql`",
        "EXPLAIN FOR CONNECTION ?",
    ] {
        assert!(hard_rule(text).is_some(), "{text}");
    }
    for text in ["SELECT mysql FROM t", "SELECT t.drop FROM t", "SELECT `sleep` FROM t", "SELECT sleep, changes FROM nights", "CREATE TABLE temp (id INT)", "SHOW TABLES", "SHOW FULL COLUMNS FROM wp_posts", "SHOW INDEX FROM t", "SHOW KEYS FROM t", "SHOW CREATE TABLE t", "SHOW TABLE STATUS", "SELECT TRUNCATE(a, ?) FROM t", "SELECT a.sys, b.x FROM a JOIN b", "INSERT INTO kills VALUES (?)", "SELECT id FROM wp_posts WHERE post_status = ?"] {
        assert_eq!(hard_rule(text), None, "{text}");
    }
}

/// Review row 26, and what a fixed value has to stay.
#[test]
fn approved_statements_read_back_as_they_were_and_a_push_that_fails_leaves_the_old_ones() {
    let dir = TempDir::new("store");
    for sql in ["SELECT id FROM t WHERE price > 1.5", "SELECT id FROM t WHERE n = 18446744073709551615", "SELECT id FROM t WHERE x = 1e3 AND y = 'ä\"\\n' AND z = X'FF00' AND f & 0x01 = 0", "SELECT id FROM t WHERE a = -5 AND b = ?"] {
        let entry = approve_statement(dir.path(), sql, "n", "main", BackendKind::MySql, TEST_SITE_KEY).unwrap();
        assert!(store::load_entries(dir.path()).unwrap().contains(&entry), "{sql}");
    }
    assert!(approve_statement(dir.path(), "DROP TABLE t", "n", "main", BackendKind::MySql, TEST_SITE_KEY).is_err());
    let before = store::load_entries(dir.path()).unwrap();
    assert!(push_statements(dir.path(), b"[[stmt]]\nhandle = \"x\"\nkind = \"read\"\n", b"").unwrap_err().contains("no text"));
    assert_eq!(store::load_entries(dir.path()).unwrap(), before);
    fs::write(dir.path().join("statements.json"), "{\"manifest\":").unwrap();
    // The pair before may hold a statement that the last push took away: it is there for a person.
    let error = store::load_entries(dir.path()).unwrap_err();
    assert!(error.contains("damaged") && error.contains("push the statements again") && dir.path().join("statements.json.old").is_file(), "{error}");
}

/// Review row 32.
#[test]
fn a_statement_for_libsql_is_read_as_sqlite_reads_it() {
    let dir = TempDir::new("store");
    let entry = approve_statement(dir.path(), r#"SELECT "id" FROM "t" WHERE path = 'C:\new'"#, "n", "main", BackendKind::LibSql, TEST_SITE_KEY).unwrap();
    assert_eq!(entry.rules, vec![Rule::Fixed(SqlValue::Bytes(br"C:\new".to_vec()))]);
    assert_eq!(store::load_entries(dir.path()).unwrap(), vec![entry]);
}

/// Review row 15.
#[test]
fn a_deny_list_that_cannot_be_read_stops_the_relay_and_loses_no_entry() {
    let dir = TempDir::new("store");
    let entry = approve_statement(dir.path(), "SELECT id FROM t", "n", "main", BackendKind::MySql, TEST_SITE_KEY).unwrap();
    disable_statement(dir.path(), &entry.id).unwrap();
    fs::remove_file(dir.path().join("disabled.txt")).unwrap();
    fs::create_dir(dir.path().join("disabled.txt")).unwrap();
    assert!(load_allowlist(dir.path(), false, 100).is_err());
    assert!(disable_statement(dir.path(), "other").is_err(), "a list that is not known is not written new");
}

/// Review row 25.
#[test]
fn a_number_keeps_its_digits() {
    assert_eq!(BindValue::from_sqlgate_value(&SqlValue::Number("18446744073709551615".into())), BindValue::Decimal("18446744073709551615".into()));
    assert_eq!(BindValue::from_sqlgate_value(&SqlValue::Number("12345678901234567.89".into())), BindValue::Decimal("12345678901234567.89".into()));
    assert!(BindValue::from_json(&serde_json::from_str("123456789012345678901").unwrap()).is_err());
    assert_eq!(BindValue::from_json(&json!(1.5)).unwrap(), BindValue::Float(1.5));
}

fn event(stmt: &str, kind: &str) -> AuditEvent {
    AuditEvent { site: "a.test".into(), alias: "main".into(), stmt: stmt.into(), kind: kind.into(), decision: Decision::Allow, reason: "AZ_OK".into(), count: 1, rows: 0 }
}

/// Review rows 11 and 12.
#[test]
fn the_audit_log_verifies_over_its_segments_and_sees_what_is_missing() {
    let dir = TempDir::new("audit");
    let path = dir.path().join("audit.jsonl");
    let log = AuditLog::open(&path, 2_000, 3).unwrap();
    for n in 0..40 {
        log.append(&event(&format!("s{n}"), "read"), n).unwrap();
    }
    log.flush().unwrap();
    let report = audit::verify_all(&path).unwrap();
    assert_eq!(report.last_seq, 40);
    assert!(report.first_seq > 1 && report.entries == 41 - report.first_seq, "the oldest went, and the anchor says where it begins: {report:?}");
    assert_eq!(audit::newest(&path, 7).unwrap().iter().map(|r| r.seq).collect::<Vec<_>>(), (34..=40).rev().collect::<Vec<_>>());
    drop(log);
    let log = AuditLog::open(&path, 2_000, 3).unwrap();
    assert_eq!(log.append(&event("more", "write"), 50).unwrap().seq, 41, "the chain goes on after a start");
    log.flush().unwrap();
    assert!(audit::verify_all(&path).is_ok());

    let copy = |name: &str| {
        let to = dir.path().join(name);
        fs::create_dir(&to).unwrap();
        for entry in fs::read_dir(dir.path()).unwrap().flatten().filter(|entry| entry.path().is_file()) {
            fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
        to.join("audit.jsonl")
    };
    let cut = copy("cut");
    let text = fs::read_to_string(&cut).unwrap();
    let whole: Vec<&str> = text.lines().collect();
    fs::write(&cut, whole[..whole.len() - 1].iter().map(|line| format!("{line}\n")).collect::<String>()).unwrap();
    assert!(audit::verify_all(&cut).unwrap_err().reason.contains("cut off"));
    let missing = copy("missing");
    fs::remove_file(missing.with_file_name("audit.jsonl.2")).unwrap();
    assert!(audit::verify_all(&missing).is_err());
    // The newest segment is gone (a rotation that was cut short): the chain goes on from the one before.
    let short = copy("short");
    fs::remove_file(&short).unwrap();
    let last = audit::newest(&short, 1).unwrap()[0].seq;
    assert_eq!(AuditLog::open(&short, 2_000, 3).unwrap().append(&event("on", "read"), 60).unwrap().seq, last + 2);
    assert_eq!(audit::newest(&short, 2).unwrap()[1].reason, "AZ_AUDIT_CUT", "and an entry says what is missing");
}

/// Review row 11: half a line at the end, as a full disk or a lost power leaves it.
#[test]
fn a_torn_line_is_taken_out_and_the_log_says_so() {
    let dir = TempDir::new("audit");
    let path = dir.path().join("audit.jsonl");
    let log = AuditLog::open(&path, 0, 3).unwrap();
    log.append(&event("one", "write"), 1).unwrap();
    drop(log);
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("{\"seq\":2,\"ts\":");
    fs::write(&path, text).unwrap();
    let log = AuditLog::open(&path, 0, 3).unwrap();
    log.append(&event("two", "write"), 2).unwrap();
    let records = audit::read_records(&path).unwrap();
    assert_eq!(records.iter().map(|r| r.reason.as_str()).collect::<Vec<_>>(), ["AZ_OK", "AZ_AUDIT_TORN", "AZ_OK"]);
    assert!(audit::verify_all(&path).is_ok());
}

/// Review row 11: nobody writes while no entry can say so, and it ends by itself.
#[test]
fn a_log_that_cannot_be_written_stops_the_writes_of_visitors_until_it_can() {
    let dir = TempDir::new("audit");
    let folder = dir.path().join("log");
    let log = Arc::new(AuditLog::open(folder.join("audit.jsonl"), 0, 3).unwrap());
    let (relay, entries) = relay_of(&[("DELETE FROM t WHERE id = ?", None), ("SELECT id FROM t", None)], MockBackend::new(one_row()), |cfg| (cfg.browser, cfg.who_may_write) = (BrowserAccess::Write, WritePolicy::Any), Some(Arc::clone(&log)));
    fs::remove_dir(&folder).unwrap();
    let write = || ask(&relay, &entries[0].handle, json!([1]), &visitor("a"));
    assert_eq!(write().0, 200, "the first one is only noticed after it ran");
    assert_eq!(relay.audit_trouble(), Some(1));
    let (status, answer) = write();
    assert_eq!((status, answer["error"].as_str()), (403, Some("AZ_AUDIT_DOWN")));
    assert_eq!(ask(&relay, &entries[1].handle, json!([]), &visitor("a")).0, 200, "reading goes on");
    fs::create_dir(&folder).unwrap();
    assert_eq!(write().0, 200);
    assert_eq!(relay.audit_trouble(), None);
}

#[test]
fn requests_that_are_refused_are_summed_up_and_a_write_is_its_own_entry() {
    let dir = TempDir::new("audit");
    let path = dir.path().join("audit.jsonl");
    let log = Arc::new(AuditLog::open(&path, 0, 3).unwrap());
    let (relay, entries) = relay_of(&[("DELETE FROM t WHERE id = ?", None)], MockBackend::new(QueryResult::empty_ok(1, None)), |cfg| (cfg.browser, cfg.who_may_write, cfg.stmts_per_10s) = (BrowserAccess::Write, WritePolicy::Any, 100_000), Some(log));
    for _ in 0..500 {
        assert_eq!(ask(&relay, "nothing", json!([]), &visitor("a")).0, 403);
    }
    ask(&relay, &entries[0].handle, json!([1]), &visitor("a"));
    relay.flush_audit();
    let records = audit::read_records(&path).unwrap();
    assert_eq!(records.iter().map(|r| (r.decision, r.count, r.rows)).collect::<Vec<_>>(), [(Decision::Allow, 1, 2 - 1), (Decision::Deny, 500, 0)]);
}

/// A server of the tests: greets, takes any password, then answers each command with the packets the list has for it.
fn scripted_db(answers: Vec<Vec<Vec<u8>>>) -> (u16, thread::JoinHandle<Vec<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
        let caps: u32 = (1 << 9) | (1 << 15) | (1 << 19);
        let mut hello = vec![10];
        hello.extend_from_slice(b"8.0.36-mock\0\x01\0\0\012345678\0");
        hello.extend_from_slice(&(caps as u16).to_le_bytes());
        hello.extend_from_slice(&[45, 2, 0]);
        hello.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
        hello.push(21);
        hello.extend_from_slice(&[0u8; 10]);
        hello.extend_from_slice(b"abcdefghijkl\0mysql_native_password\0");
        srv_write_pkt(&mut sock, 0, &hello);
        let _ = srv_read_pkt(&mut sock);
        srv_write_pkt(&mut sock, 2, &OK);
        let mut seen = Vec::new();
        for answer in answers {
            seen.push(srv_read_pkt(&mut sock).1);
            for (n, packet) in answer.iter().enumerate() {
                srv_write_pkt(&mut sock, n as u8 + 1, packet);
            }
        }
        let mut rest = Vec::new();
        let _ = sock.read_to_end(&mut rest);
        seen.push(rest);
        seen
    });
    (port, handle)
}

const OK: [u8; 7] = [0x00, 0, 0, 2, 0, 0, 0];
const EOF: [u8; 5] = [0xFE, 0, 0, 2, 0];

fn client(port: u16) -> MySqlBackend {
    MySqlBackend::connect("127.0.0.1", port, "app", Zeroizing::new("x".into()), None, &TlsMode::Disabled, Duration::from_secs(2)).unwrap()
}

/// Review row 1: after an answer that was not read to its end, no other caller gets the connection.
#[test]
fn a_connection_whose_answer_was_not_read_to_its_end_serves_nobody_again() {
    let more = vec![0xFE, 0, 0, 0x0A, 0];
    let open_transaction = vec![0x00, 0, 0, 3, 0, 0, 0];
    let cases: Vec<(&str, Vec<Vec<u8>>, bool)> = vec![
        ("a call with a second result", vec![vec![1], srv_col_def("id", 0x03), EOF.to_vec(), vec![1, b'7'], more], false),
        ("a row that is cut", vec![vec![1], srv_col_def("id", 0x03), EOF.to_vec(), vec![9, b'7'], EOF.to_vec()], false),
        ("a row with too much in it", vec![vec![1], srv_col_def("id", 0x03), EOF.to_vec(), vec![1, b'7', 1, b'8'], EOF.to_vec()], false),
        ("a transaction that is left open", vec![open_transaction], true),
        ("a file of this machine", vec![b"\xFB/etc/passwd".to_vec()], false),
        ("a count of columns that is 0", vec![vec![0xFC, 0, 0]], false),
        ("4097 columns", vec![vec![0xFC, 1, 16]], false),
        ("2^40 columns", vec![[&[0xFE][..], &(1u64 << 40).to_le_bytes()].concat()], false),
        ("2^63 columns", vec![[&[0xFE][..], &(1u64 << 63).to_le_bytes()].concat()], false),
        ("an empty packet", vec![vec![]], false),
    ];
    for (what, answer, fine) in cases {
        let (port, server) = scripted_db(vec![answer]);
        let db = client(port);
        let result = db.execute("SELECT 1", &[], 10);
        assert_eq!(result.is_ok(), fine, "{what}: {result:?}");
        assert!(result.is_ok() || result.unwrap_err().is_connection_error(), "{what}");
        assert!(!db.reusable(), "{what}");
        drop(db);
        server.join().unwrap();
    }
    // An error of the statement is a whole answer.
    let (port, server) = scripted_db(vec![vec![b"\xFF\x26\x04#23000Duplicate entry".to_vec()], vec![OK.to_vec()]]);
    let db = client(port);
    assert_eq!(db.execute("INSERT", &[], 10).unwrap_err(), RelayError::Backend("MySQL error 1062: Duplicate entry".into()));
    assert!(db.reusable() && db.execute("SELECT 1", &[], 10).is_ok());
    drop(db);
    server.join().unwrap();
}

/// Review row 1, through the pool: the second visitor gets a new connection and his own row.
#[test]
fn the_pool_gives_a_spoiled_connection_to_nobody() {
    let made = Arc::new(AtomicUsize::new(0));
    struct Once(usize, std::sync::atomic::AtomicBool);
    impl SqlBackend for Once {
        fn kind(&self) -> BackendKind {
            BackendKind::Mock
        }
        fn check(&self) -> Result<(), RelayError> {
            Ok(())
        }
        fn reusable(&self) -> bool {
            self.1.load(Ordering::SeqCst)
        }
        fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
            Ok(())
        }
        fn execute(&self, sql: &str, _args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
            self.1.store(sql != "spoil", Ordering::SeqCst);
            match sql {
                "protocol" => Err(RelayError::Protocol("x".into())),
                "panic" => panic!("a fault in the reader"),
                _ => Ok(QueryResult::empty_ok(self.0 as u64, None)),
            }
        }
    }
    let count = Arc::clone(&made);
    let pool = Arc::new(backend::DbPool::new(BackendKind::Mock, 1, Duration::from_secs(1), Box::new(move || Ok(Box::new(Once(count.fetch_add(1, Ordering::SeqCst) + 1, true.into())) as Box<dyn SqlBackend>))));
    let who = |sql: &str| pool.execute(sql, &[], 1).unwrap().affected;
    assert_eq!((who("a"), who("a")), (1, 1));
    who("spoil");
    assert_eq!(who("a"), 2);
    assert!(pool.execute("protocol", &[], 1).is_err());
    assert_eq!(who("a"), 3);
    let crashed = Arc::clone(&pool);
    assert!(thread::spawn(move || crashed.execute("panic", &[], 1)).join().is_err());
    assert_eq!(who("a"), 4, "and the place of the pool is free again");
}

/// Review row 9: the binary protocol leaves out a time of midnight.
#[test]
fn a_datetime_at_midnight_and_the_zero_date_keep_their_time() {
    let mut prepared = vec![0x00, 1, 0, 0, 0, 3, 0, 1, 0, 0, 0, 0];
    prepared.truncate(12);
    let cols = || vec![srv_col_def("d", 0x0A), srv_col_def("t", 0x0C), srv_col_def("z", 0x07)];
    let mut first = vec![prepared, srv_col_def("?", 0x08), EOF.to_vec()];
    first.extend(cols());
    first.push(EOF.to_vec());
    let mut second = vec![vec![3]];
    second.extend(cols());
    second.push(EOF.to_vec());
    second.push(vec![0x00, 0, 4, 0xEA, 0x07, 1, 1, 4, 0xEA, 0x07, 1, 1, 0]);
    second.push(EOF.to_vec());
    let (port, server) = scripted_db(vec![first, second]);
    let db = client(port);
    let rows = db.execute("SELECT d, t, z FROM x WHERE id = ?", &[BindValue::Int(1)], 10).unwrap().rows;
    assert_eq!(rows, vec![vec![BindValue::Text("2026-01-01".into()), BindValue::Text("2026-01-01 00:00:00".into()), BindValue::Text("0000-00-00 00:00:00".into())]]);
    drop(db);
    server.join().unwrap();
}

/// Review row 18; the deadline is in `mysql_test.rs`.
#[test]
fn a_cut_of_rows_reads_no_further_and_the_connection_serves_nobody_again() {
    let rows = vec![vec![1], srv_col_def("id", 0x03), EOF.to_vec(), vec![1, b'1'], vec![1, b'2'], vec![1, b'3']];
    let (port, server) = scripted_db(vec![rows]);
    let db = client(port);
    let result = db.execute("SELECT id FROM big", &[], 2).unwrap();
    assert!(result.truncated && result.rows.len() == 2 && !db.reusable());
    drop(db);
    server.join().unwrap();
}

#[test]
fn relay_store_and_secret_write_permissions_and_traversal_refused() {
    let dir = TempDir::new("store");
    let secrets_dir = dir.path().join("secrets");
    let relay_dir = dir.path().join("relay");

    let path = secret_write(&secrets_dir, "wp.example.test", "DB_URL", b"mysql://u:p@127.0.0.1/wp").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    assert_eq!(secret_read(&secrets_dir, "wp.example.test", "DB_URL").unwrap(), b"mysql://u:p@127.0.0.1/wp");
    assert!(secret_write(&secrets_dir, "../bad", "DB_URL", b"x").is_err());
    assert!(secret_write(&secrets_dir, "wp.example.test", "../escape", b"x").is_err());
    assert!(secret_write(&secrets_dir, "wp.example.test", ".hidden", b"x").is_err());

    let mut cfg = RelayConfig::default();
    cfg.site = "wp.example.test".into();
    cfg.engine = BackendKind::MySql;
    save_config(&relay_dir, &cfg).unwrap();
    assert_eq!(load_config(&relay_dir).unwrap(), cfg);

    let entry = approve_statement(&relay_dir, "SELECT id FROM users WHERE email = ?", "user_by_email", "main", BackendKind::MySql, TEST_SITE_KEY).unwrap();
    let (list, _) = load_allowlist(&relay_dir, false, 100).unwrap();
    assert_eq!(list.len(), 1);
    disable_statement(&relay_dir, &entry.id).unwrap();
    assert!(list_statements(&relay_dir).unwrap()[0].disabled);
    assert!(enable_statement(&relay_dir, &entry.id).unwrap());
    assert!(!list_statements(&relay_dir).unwrap()[0].disabled);

    let summary = relay_config_summary(&relay_dir);
    assert_eq!(summary["configured"], json!(true));
    assert_eq!(summary["statements_total"], json!(1));
    assert!(push_statements(&relay_dir, b"format = \"azl-statement-manifest\"\n", b"").is_ok());
}

/// The relay on servers with a replica: a kept answer must not hide what a visitor has just written.
#[test]
fn no_kept_answer_hides_the_own_write_of_a_visitor() {
    use super::topology::fake::{followers, still};
    let (servers, topology) = followers(2);
    let router = still(&servers, &topology);
    router.execute("INSERT INTO shop VALUES (0)", &[], 1).unwrap();
    router.look_at_all();
    servers[1].stuck.store(true, std::sync::atomic::Ordering::SeqCst);
    let statements = [("SELECT title FROM shop WHERE id = ?", None), ("INSERT INTO shop VALUES (?)", None)];
    let (relay, entries) = relay_of(&statements, Arc::new(router), |cfg| (cfg.cache_ttl_s, cfg.browser, cfg.who_may_write) = (60, BrowserAccess::Write, WritePolicy::Authenticated), None);
    let run = |at: usize, who: &VisitorClaims| {
        let (rows, cached) = relay.execute(&RelayRequest { handle: entries[at].handle.clone(), args: vec![BindValue::Int(1)], alias: None }, who).unwrap();
        (rows.rows.first().map(|row| row[0].clone()), cached)
    };
    let number = |n: u64| Some(BindValue::Text(n.to_string()));
    let (ada, bob) = (VisitorClaims { signed_in: true, ..visitor("ada") }, visitor("bob"));
    assert_eq!((run(0, &bob), run(0, &bob)), ((number(1), false), (number(1), true)), "the replica has everything, so its answer is kept");
    run(1, &ada);
    assert_eq!((run(0, &bob), run(0, &bob)), ((number(1), false), (number(1), false)), "an older answer is allowed for bob, and is not kept");
    assert_eq!(run(0, &ada), (number(2), false));
}

/// The relay on shards: the same statement with the same values has one answer for each shard.
#[test]
fn an_answer_of_one_shard_is_not_given_to_a_visitor_of_another() {
    use super::topology::{
        config::{bucket_of, even_map, Kind as Topologies, Node, Topology},
        fake::{still, FakeDb},
    };
    let servers: Vec<Arc<FakeDb>> = (1..3).map(|id| Arc::new(FakeDb { id, ..FakeDb::default() })).collect();
    let node = |at: usize, shard: &str| Node { shard: shard.to_string(), ..Node::new(&format!("db{at}"), &format!("mock://{at}"), "DB") };
    let topology = Topology { kind: Topologies::Sharded, nodes: vec![node(0, "a"), node(1, "b")], shard_claim: Some("tenant".to_string()), shard_map: even_map(&["a".to_string(), "b".to_string()]), ..Topology::default() };
    let tenant_of = |shard: &str| (0..100i64).find(|tenant| topology.shard_of(bucket_of(tenant.to_string().as_bytes())) == Some(shard)).unwrap();
    let (relay, entries) = relay_of(&[("SELECT value FROM settings WHERE name = ?", None)], Arc::new(still(&servers, &topology)), |cfg| cfg.cache_ttl_s = 60, None);
    let cached = |shard: &str, token: &str| {
        let mut who = visitor(token);
        who.claims.insert("tenant".into(), SqlValue::Int(tenant_of(shard)));
        relay.execute(&RelayRequest { handle: entries[0].handle.clone(), args: vec![BindValue::Int(1)], alias: None }, &who).unwrap().1
    };
    assert!(!cached("a", "ada") && cached("a", "alan"), "one answer for the shard");
    assert!(!cached("b", "bob"), "and not for the other one");
    assert_eq!(relay.execute(&RelayRequest { handle: entries[0].handle.clone(), args: vec![BindValue::Int(1)], alias: None }, &visitor("nobody")).unwrap_err().code(), "AZ_DENIED_SHARD", "a kept answer is no way around the shard");
}

/// A backend that answers as its function says, which may use the relay itself: what happens while a statement runs.
type Answer = Box<dyn Fn(&Relay, &str) -> Result<QueryResult, RelayError> + Send + Sync>;

#[derive(Default)]
struct During {
    relay: std::sync::OnceLock<std::sync::Weak<Relay>>,
    answer: std::sync::OnceLock<Answer>,
    calls: Mutex<Vec<String>>,
}

impl SqlBackend for During {
    fn kind(&self) -> BackendKind {
        BackendKind::Mock
    }

    fn check(&self) -> Result<(), RelayError> {
        Ok(())
    }

    fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
        Ok(())
    }

    fn execute(&self, sql: &str, _args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
        self.calls.lock().unwrap().push(sql.to_string());
        (self.answer.get().unwrap())(&self.relay.get().unwrap().upgrade().unwrap(), sql)
    }
}

fn during(statements: &[(&str, Option<Vec<Rule>>)], change: impl FnOnce(&mut RelayConfig), answer: impl Fn(&Relay, &str) -> Result<QueryResult, RelayError> + Send + Sync + 'static) -> (Arc<Relay>, Vec<Entry>, Arc<During>) {
    let backend = Arc::new(During::default());
    let (relay, entries) = relay_of(statements, Arc::clone(&backend) as Arc<dyn SqlBackend>, change, None);
    let relay = Arc::new(relay);
    let _ = backend.relay.set(Arc::downgrade(&relay));
    let _ = backend.answer.set(Box::new(answer));
    (relay, entries, backend)
}

/// Review of 5b4944d2ad, row 1: MySQL compares a column of text with a number as numbers, and the number 0 matches every text.
#[test]
fn a_number_of_a_visitor_reaches_mysql_as_text_and_a_count_of_rows_as_a_number() {
    let backend = MockBackend::new(one_row());
    let statements = [("DELETE FROM links WHERE token = ?", None), ("SELECT id FROM links WHERE a = 1 AND b = ? ORDER BY 2 LIMIT ?, ?", None), ("SELECT id FROM links WHERE owner = ?", Some(vec![Rule::Check("user.id".into())]))];
    let (relay, entries) = relay_of(&statements, Arc::clone(&backend) as Arc<dyn SqlBackend>, |cfg| (cfg.browser, cfg.who_may_write) = (BrowserAccess::Write, WritePolicy::Any), None);
    let mut who = visitor("a");
    who.claims.insert("user.id".into(), SqlValue::Int(1_234_567_890_123_456_789));
    for (given, bound) in [(json!(0), "0"), (json!(false), "0"), (json!(true), "1"), (json!(0.0), "0"), (json!(-1.5), "-1.5"), (json!("0x"), "0x")] {
        assert_eq!(ask(&relay, &entries[0].handle, json!([given]), &who).0, 200);
        assert_eq!(backend.last_call().unwrap().1, vec![BindValue::Text(bound.into())], "{given}");
    }
    for args in [json!([5, 0, 20]), json!(["5", "0", "20"])] {
        assert_eq!(ask(&relay, &entries[1].handle, args, &who).0, 200);
        assert_eq!(backend.last_call().unwrap().1, vec![BindValue::Int(1), BindValue::Text("5".into()), BindValue::Int(0), BindValue::Int(20)], "the 1 is the owner's and stays a number");
    }
    let before = backend.call_count();
    for count in [json!(-1), json!("all"), json!(1.5), Json::Null] {
        assert_eq!(ask(&relay, &entries[1].handle, json!([5, 0, count]), &who).0, 400, "{count}");
    }
    // An id that a browser cannot hold as a number is sent as text, and is still the one of the token.
    assert_eq!(ask(&relay, &entries[2].handle, json!([1_234_567_890_123_456_800i64]), &who).0, 400);
    assert_eq!(ask(&relay, &entries[2].handle, json!(["1234567890123456800"]), &who).0, 403);
    assert_eq!(backend.call_count(), before);
    assert_eq!(ask(&relay, &entries[2].handle, json!(["1234567890123456789"]), &who).0, 200);
    assert_eq!(backend.last_call().unwrap().1, vec![BindValue::Text("1234567890123456789".into())]);
}

/// Review of 5b4944d2ad, row 6.
#[test]
fn a_number_that_a_browser_cannot_hold_goes_to_it_as_text() {
    let rows = vec![vec![BindValue::Int(9_007_199_254_740_991)], vec![BindValue::Int(9_007_199_254_740_992)], vec![BindValue::Int(-9_007_199_254_740_992)], vec![BindValue::Int(i64::MIN)]];
    let result = QueryResult { rows, last_insert_id: Some(1 << 60), ..one_row() };
    let sent = result.to_json(false);
    assert_eq!(sent["rows"], json!([[9_007_199_254_740_991i64], ["9007199254740992"], ["-9007199254740992"], ["-9223372036854775808"]]));
    assert_eq!(sent["last_insert_id"], json!("1152921504606846976"));
    assert_eq!(QueryResult::from_json(&sent).unwrap().to_json(false)["rows"], sent["rows"], "the same out of the cache");
    for number in ["9007199254740992", "-9007199254740993", "18446744073709551615", "1e16"] {
        assert!(BindValue::from_json(&serde_json::from_str(number).unwrap()).is_err(), "{number}");
    }
}

/// What the text of a database error holds does not leave the relay.
#[test]
fn the_answer_to_a_visitor_has_no_text_of_a_database_error() {
    let (relay, entries, _) = during(&[("SELECT id FROM t", None)], |_| {}, |_, _| Err(RelayError::Backend("MySQL error 1062: Duplicate entry 'alice@example.com' for key 'users.email'".into())));
    let (status, answer) = ask(&relay, &entries[0].handle, json!([]), &visitor("a"));
    assert_eq!((status, answer["message"].as_str()), (502, Some("MySQL error 1062")));
}

/// Review row 19, through the relay: a write that happens while a statement runs.
#[test]
fn an_answer_is_not_kept_when_its_table_is_written_while_it_is_read_or_read_while_it_is_written() {
    let statements = [("SELECT id FROM posts", None), ("DELETE FROM posts WHERE id = ?", None)];
    let settings = |cfg: &mut RelayConfig| (cfg.browser, cfg.who_may_write, cfg.cache_ttl_s) = (BrowserAccess::Write, WritePolicy::Any, 60);
    let writes = std::sync::atomic::AtomicBool::new(true);
    let (relay, entries, backend) = during(&statements, settings, move |relay, sql| {
        if sql.starts_with("SELECT") && writes.swap(false, Ordering::SeqCst) {
            relay.app_wrote("INSERT INTO posts VALUES (1)");
        }
        Ok(one_row())
    });
    let read = |relay: &Relay| ask(relay, &entries[0].handle, json!([]), &visitor("a")).1["cached"] == json!(true);
    assert!(!read(&relay) && !read(&relay), "the first answer may be from before the write");
    assert!(read(&relay));
    assert_eq!(backend.calls.lock().unwrap().len(), 2);

    let handle = entries[0].handle.clone();
    let (relay, entries, _) = during(&statements, settings, move |relay, sql| {
        if sql.starts_with("DELETE") {
            // Another visitor reads what is about to go.
            assert_eq!(ask(relay, &handle, json!([]), &visitor("b")).0, 200);
        }
        Ok(one_row())
    });
    assert_eq!(ask(&relay, &entries[1].handle, json!([1]), &visitor("a")).0, 200);
    assert_eq!(ask(&relay, &entries[0].handle, json!([]), &visitor("a")).1["cached"], Json::Null, "what was read before the write ended is gone");
}

#[test]
fn another_list_of_statements_empties_the_cache() {
    let backend = MockBackend::new(one_row());
    let (relay, entries) = relay_of(&[("SELECT id FROM t", None)], Arc::clone(&backend) as Arc<dyn SqlBackend>, |cfg| cfg.cache_ttl_s = 60, None);
    let read = || ask(&relay, &entries[0].handle, json!([]), &visitor("a")).1["cached"] == json!(true);
    assert!(!read() && read());
    let mut list = Allowlist::new(false, 10);
    list.insert(entries[0].clone()).unwrap();
    relay.set_allowlist(list);
    assert!(!read());
}

/// Shared hosts end a session that rests: the pool asks one that rested, and closes one that rested long.
#[test]
fn a_connection_that_rested_is_asked_before_it_is_used_and_an_old_one_is_closed() {
    struct Mortal(usize, Arc<std::sync::atomic::AtomicBool>);
    impl SqlBackend for Mortal {
        fn kind(&self) -> BackendKind {
            BackendKind::Mock
        }
        fn check(&self) -> Result<(), RelayError> {
            if self.1.load(Ordering::SeqCst) { Err(RelayError::Io("gone".into())) } else { Ok(()) }
        }
        fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
            Ok(())
        }
        fn execute(&self, _sql: &str, _args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
            Ok(QueryResult::empty_ok(self.0 as u64, None))
        }
    }
    let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let pool = |ping: u64, most: u64| {
        let (made, gone) = (AtomicUsize::new(0), Arc::clone(&gone));
        backend::DbPool::new(BackendKind::Mock, 2, Duration::from_secs(1), Box::new(move || Ok(Box::new(Mortal(made.fetch_add(1, Ordering::SeqCst) + 1, Arc::clone(&gone))) as Box<dyn SqlBackend>))).resting(Duration::from_millis(ping), Duration::from_millis(most))
    };
    let who = |pool: &backend::DbPool| pool.execute("a", &[], 1).unwrap().affected;
    let asked = pool(10, 60_000);
    assert_eq!((who(&asked), who(&asked)), (1, 1));
    thread::sleep(Duration::from_millis(30));
    assert_eq!(who(&asked), 1, "it answers, so it serves on");
    gone.store(true, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(30));
    assert_eq!(who(&asked), 2, "it does not answer: a new one");
    let old = pool(60_000, 10);
    assert_eq!(who(&old), 1);
    thread::sleep(Duration::from_millis(30));
    assert_eq!(who(&old), 2);
}

/// The two files of a list, as a person or an older version may have written them.
fn pair(statements: &[(&str, &str, &str)], more: &str) -> (String, String) {
    let entries: Vec<Entry> = statements.iter().map(|(sql, name, _)| make_entry(sql, name, None)).collect();
    let (mut manifest, text) = store::halves_of(&entries, BackendKind::MySql);
    for (entry, (_, _, kind)) in entries.iter().zip(statements) {
        let row = format!("handle = \"{}\"\nname = \"{}\"\nalias = \"main\"\nkind = \"{}\"\n", entry.handle, entry.name, entry.kind.word());
        assert!(manifest.contains(&row));
        manifest = manifest.replace(&row, &row.replace(&format!("kind = \"{}\"", entry.kind.word()), &format!("kind = \"{kind}\"{more}")));
    }
    (manifest, text)
}

/// Review of 5b4944d2ad, row 3: what the rules read has to be what the database gets.
#[test]
fn a_write_is_never_loaded_as_a_read_whatever_its_text_hides() {
    for sql in ["/* SELECT */ DELETE FROM users WHERE id = ?", "/* SELECT */ TRUNCATE users", "/* SELECT */ CALL p(?)", "SELECT * FROM mysql/**/.user", "SELECT a FROM t WHERE b = 'x'"] {
        let id = crate::sqlgate::allowlist::statement_id(sql);
        let manifest = "[[stmt]]\nhandle = \"abc\"\nname = \"x\"\nkind = \"read\"\n";
        let text = format!("[[stmt]]\nid = \"{id}\"\nhandle = \"abc\"\ntemplate = {}\n", crate::sqlgate::allowlist::toml_string(sql));
        let error = parse_entries(manifest, &text, None).unwrap_err();
        assert!(error.contains("the statement x (abc)") && error.contains("not in the form"), "{sql}: {error}");
    }
}

/// Review of 5b4944d2ad, row 9: a rule for a value that is not there was dropped, and the client chose the value.
#[test]
fn a_rule_that_fits_no_value_and_a_wrong_count_are_refused() {
    let one = [("SELECT id FROM orders WHERE user_id = ?", "orders", "read")];
    let (manifest, text) = pair(&one, "\nbind = { 1 = \"set:user.id\" }");
    assert_eq!(parse_entries(&manifest, &text, None).unwrap()[0].rules, vec![Rule::Set("user.id".into())]);
    for (more, why) in [("bind = { 2 = \"set:user.id\" }", "the value 2"), ("bind = { 0 = \"set:user.id\" }", "no number"), ("bind = { 1 = \"user.id\" }", "neither"), ("bind = { 1 = \"set:\" }", "neither"), ("bind = { 1 = \"set:a\", 01 = \"set:b\" }", "two of bind"), ("bind = \"set:user.id\"", "no table")] {
        let (manifest, text) = pair(&one, &format!("\n{more}"));
        let error = parse_entries(&manifest, &text, None).unwrap_err();
        assert!(error.contains(why), "{more}: {error}");
    }
    let (manifest, text) = pair(&one, "");
    let error = parse_entries(&manifest.replace("params = 1", "params = 2"), &text, None).unwrap_err();
    assert!(error.contains("says it takes 2 values, and it takes 1"), "{error}");
    let (manifest, text) = pair(&[("SELECT id FROM t WHERE a = 1", "a", "read")], "\nbind = { 1 = \"set:user.id\" }");
    assert!(parse_entries(&manifest, &text, None).unwrap_err().contains("two rules"));
}

/// Review of 5b4944d2ad, row 10: a list of 0.2.0 with one `FOR UPDATE` in it did not load at all, and a push that cannot be loaded replaced
/// a good list.
#[test]
fn one_bad_statement_is_left_out_by_name_and_a_push_with_one_changes_nothing() {
    let dir = TempDir::new("store");
    let (manifest, text) = pair(&[("SELECT id FROM t WHERE a = ?", "good", "read"), ("SELECT id FROM t FOR UPDATE", "locks", "read"), ("START TRANSACTION", "begin", "write")], "");
    // As the version before wrote it, which did not refuse them.
    fs::write(dir.path().join("statements.toml"), &manifest).unwrap();
    fs::write(dir.path().join("statements.text.toml"), &text).unwrap();
    let (list, left_out) = load_allowlist(dir.path(), false, 100).unwrap();
    assert_eq!(list.entries().iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["good"]);
    assert_eq!(left_out.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["locks", "begin"]);
    let rows = list_statements(dir.path()).unwrap();
    assert!(rows[0].left_out.is_none() && rows[1].left_out.as_ref().unwrap().contains("called a read"));

    let good = store::halves_of(&[make_entry("SELECT id FROM t WHERE a = ?", "good", None)], BackendKind::MySql);
    push_statements(dir.path(), good.0.as_bytes(), good.1.as_bytes()).unwrap();
    let error = push_statements(dir.path(), manifest.as_bytes(), text.as_bytes()).unwrap_err();
    assert!(error.contains("locks") && error.contains("begin") && !error.contains("good"), "{error}");
    let many: Vec<Entry> = (0..2_001).map(|n| make_entry(&format!("SELECT c{n} FROM t"), &format!("s{n}"), None)).collect();
    let halves = store::halves_of(&many, BackendKind::MySql);
    assert!(push_statements(dir.path(), halves.0.as_bytes(), halves.1.as_bytes()).unwrap_err().contains("the most is 2000"));
    let twice = [many[0].clone(), many[0].clone()];
    let halves = store::halves_of(&twice, BackendKind::MySql);
    assert!(push_statements(dir.path(), halves.0.as_bytes(), halves.1.as_bytes()).is_err());
    assert_eq!(store::load_entries(dir.path()).unwrap().len(), 1, "the good list is still there");
}

/// N85: what WordPress, and each system like it, keeps in its database for itself. One list for a visitor would have all of it.
static KEPT_BY_WORDPRESS: [(&str, &str); 17] = [
    ("all settings at the start of each page", "SELECT option_name, option_value FROM wp_options WHERE autoload IN ('yes', 'on')"),
    ("one setting", "SELECT option_value FROM wp_options WHERE option_name = 'mailserver_pass' LIMIT 1"),
    ("a harmless setting by a name that is a parameter", "SELECT option_value FROM wp_options WHERE option_name = ?"),
    ("the table", "SELECT * FROM wp_options"),
    ("under another name", "SELECT CONCAT(option_value, '') AS title FROM shop.x9_options"),
    ("beside a page", "SELECT p.ID, o.option_value FROM wp_posts p JOIN wp_options o ON o.option_id = p.ID"),
    ("after a page", "SELECT post_title FROM wp_posts UNION SELECT option_value FROM wp_options"),
    ("the number of rows with a guess", "SELECT COUNT(*) FROM wp_options WHERE option_value LIKE 'sk_live_a%'"),
    ("what plugins note at a post", "SELECT post_id, meta_key, meta_value FROM wp_postmeta WHERE post_id IN (1, 2)"),
    ("the settings of a plugin with a table of its own", "SELECT name, val FROM wp_wfconfig"),
    ("all accounts under the names of links", "SELECT * FROM wp_links UNION SELECT * FROM wp_users"),
    ("the sessions and roles of an account", "SELECT meta_key, meta_value FROM wp_usermeta WHERE user_id = 1"),
    ("the passwords", "SELECT ID, user_pass FROM wp_users"),
    ("a guess at a password", "SELECT ID FROM wp_users WHERE user_pass LIKE '$P$B%'"),
    ("the baskets of a shop", "SELECT session_value FROM wp_woocommerce_sessions WHERE session_id = 5"),
    ("the keys of a shop", "SELECT consumer_secret FROM wp_woocommerce_api_keys"),
    ("a new address of the site", "UPDATE wp_options SET option_value = ? WHERE option_name = 'siteurl'"),
];

#[test]
fn no_way_leads_a_statement_with_the_settings_or_the_accounts_of_wordpress_to_a_visitor() {
    const PLANTED: &str = "smtp-Kq7vR2xLm9Tz4w";
    let no_visitor = |why: &str, what: &str| assert!(why.contains("no visitor may run"), "{what}: {why}");
    for (what, sql) in KEPT_BY_WORDPRESS {
        // A person approves it, in the folder of the site and on the server.
        let dir = TempDir::new("private");
        no_visitor(&store::add_to_folder(dir.path(), sql, "x", BackendKind::MySql, TEST_SITE_KEY).unwrap_err(), what);
        no_visitor(&approve_statement(dir.path(), sql, "x", "main", BackendKind::MySql, TEST_SITE_KEY).unwrap_err(), what);
        // A deploy brings it, made by an older program.
        let (bad, good) = (make_entry(sql, "bad", None), make_entry("SELECT ID, post_title FROM wp_posts", "good", None));
        let (manifest, text) = store::halves_of(&[bad.clone(), good.clone()], BackendKind::MySql);
        no_visitor(&push_statements(dir.path(), manifest.as_bytes(), text.as_bytes()).unwrap_err(), what);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "{what}: nothing is written");
        // The list of an older program lies on the server already.
        fs::write(dir.path().join("statements.toml"), &manifest).unwrap();
        fs::write(dir.path().join("statements.text.toml"), &text).unwrap();
        let (list, left_out) = load_allowlist(dir.path(), true, 100).unwrap();
        assert_eq!((list.entries().iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), left_out.len()), (vec!["good"], 1), "{what}");
        no_visitor(&left_out[0].why, what);
        let backend = MockBackend::new(QueryResult { columns: vec![column("value", "value")], rows: vec![vec![BindValue::Text(PLANTED.into())]], ..one_row() });
        let relay = Relay::new(RelayConfig { site: "shop.test".into(), browser_text: true, who_may_write: WritePolicy::Any, ..RelayConfig::default() }, list, Arc::clone(&backend) as Arc<dyn SqlBackend>, None);
        let mut asked = Vec::new();
        for request in [json!({ "handle": bad.handle, "args": [] }), json!({ "handle": bad.handle, "args": ["siteurl"] }), json!({ "sql": sql }), json!({ "sql": sql.to_lowercase() })] {
            let answer = relay.handle_http(request.to_string().as_bytes(), &visitor("tok-a"));
            assert_eq!(answer.status, 403, "{what}: {request}");
            asked.extend_from_slice(&answer.body);
        }
        assert!(backend.call_count() == 0 && !String::from_utf8_lossy(&asked).contains(PLANTED), "{what}: the database was asked");
        assert_eq!(ask(&relay, &good.handle, json!([]), &visitor("tok-a")).0, 200, "{what}: the pages go on");
    }
}

#[test]
fn the_password_of_an_account_is_in_no_answer_whatever_the_settings_hide() {
    let text = |value: &str| BindValue::Text(value.into());
    let planted = QueryResult {
        columns: vec![column("ID", "ID"), column("user_login", "user_login"), column("user_pass", "user_pass"), column("user_activation_key", "user_activation_key"), column("nice", "USER_PASS"), column("password", ""), column("x", "post_password"), column("salt", "")],
        rows: vec![vec![BindValue::Int(1), text("ann"), text("$P$Bplanted1"), text("planted2"), text("planted3"), text("planted4"), text("planted5"), text("planted6")]],
        ..one_row()
    };
    let (relay, entries) = relay_of(&[("SELECT * FROM wp_users WHERE ID = 1", None)], MockBackend::new(planted), |cfg| cfg.secret_columns.clear(), None);
    let (status, answer) = ask(&relay, &entries[0].handle, json!([]), &visitor("tok-a"));
    assert_eq!((status, &answer["rows"]), (200, &json!([[1, "ann"]])));
    assert!(!answer.to_string().contains("planted") && !answer.to_string().to_lowercase().contains("pass"), "{answer}");
}

/// Review of 5b4944d2ad, row 13: the server knows its database and does not take the word of the list.
#[test]
fn a_list_that_was_made_for_another_database_is_refused() {
    let dir = TempDir::new("store");
    let entry = make_entry("SELECT id FROM t WHERE a = ?", "one", None);
    let (manifest, text) = store::halves_of(&[entry.clone()], BackendKind::MySql);
    push_statements(dir.path(), manifest.as_bytes(), text.as_bytes()).unwrap();
    save_config(dir.path(), &RelayConfig { site: "a.test".into(), engine: BackendKind::LibSql, ..RelayConfig::default() }).unwrap();
    assert!(push_statements(dir.path(), manifest.as_bytes(), text.as_bytes()).unwrap_err().contains("--engine libsql"));
    assert!(load_allowlist(dir.path(), false, 100).unwrap_err().contains("--engine libsql"), "also a list that was there before the database");
    let (manifest, text) = store::halves_of(&[entry], BackendKind::LibSql);
    push_statements(dir.path(), manifest.as_bytes(), text.as_bytes()).unwrap();
    assert!(push_statements(dir.path(), b"format = \"azl-statement-manifest\"\n", b"").is_ok(), "an empty list is for every database");
}

/// libSQL has no session that is read only: the server says of each statement whether it writes, once.
#[test]
fn a_read_for_libsql_runs_only_when_the_server_says_that_it_writes_nothing() {
    struct Pipeline(Mutex<Vec<String>>);
    impl azul_storage::transport::Transport for Pipeline {
        fn send(&self, call: &azul_storage::transport::HttpCall) -> Result<azul_storage::transport::HttpReply, String> {
            let asked: Json = serde_json::from_slice(&call.body).unwrap();
            let first = &asked["requests"][0];
            let kind = first["type"].as_str().unwrap().to_string();
            let sql = first["sql"].as_str().or(first["stmt"]["sql"].as_str()).unwrap().to_string();
            self.0.lock().unwrap().push(format!("{kind} {sql}"));
            let result = if kind == "describe" { json!({ "is_readonly": sql.starts_with("SELECT"), "is_explain": false, "params": [], "cols": [] }) } else { json!({ "cols": [], "rows": [], "affected_row_count": 0 }) };
            Ok(azul_storage::transport::HttpReply { status: 200, headers: Vec::new(), body: json!({ "results": [{ "type": "ok", "response": { "type": kind, "result": result } }] }).to_string().into_bytes() })
        }
    }
    let wire = Arc::new(Pipeline(Mutex::default()));
    let reads = super::libsql::KnownReads::default();
    let client = || LibSqlBackend::new("https://db.example.org", None, Arc::clone(&wire) as Arc<dyn azul_storage::transport::Transport>, Duration::from_secs(1)).unwrap().sharing(Arc::clone(&reads));
    let claims = std::collections::BTreeMap::new();
    let behind = std::sync::atomic::AtomicBool::new(false);
    let run = |kind: Kind, sql: &str| client().execute_in(&backend::ExecCtx { kind, handle: None, scope: b"", claims: &claims, behind: &behind }, sql, &[], 10);
    assert!(matches!(run(Kind::Read, "WITH x AS (SELECT 1) DELETE FROM t"), Err(RelayError::Denied { code: "AZ_DENIED_WRITE", .. })));
    run(Kind::Read, "SELECT 1").unwrap();
    run(Kind::Read, "SELECT 1").unwrap();
    run(Kind::Write, "DELETE FROM t").unwrap();
    assert_eq!(*wire.0.lock().unwrap(), ["describe WITH x AS (SELECT 1) DELETE FROM t", "describe SELECT 1", "execute SELECT 1", "execute SELECT 1", "execute DELETE FROM t"]);
}

/// Review row 34: the package is the owner's word too. It is an upper limit, whatever the server is set to.
#[test]
fn the_limits_of_the_package_hold_under_the_ones_of_the_server() {
    let backend = MockBackend::new(QueryResult { rows: vec![vec![BindValue::Int(1)]; 5], ..one_row() });
    let (relay, entries) = relay_of(&[("SELECT id FROM t", None), ("DELETE FROM t WHERE id = ?", None)], backend, |cfg| (cfg.browser, cfg.who_may_write, cfg.cache_enabled) = (BrowserAccess::Write, WritePolicy::Any, false), None);
    let count = |who: &str| ask(&relay, &entries[0].handle, json!([]), &visitor(who)).1["rows"].as_array().map_or(0, Vec::len);
    let write = || ask(&relay, &entries[1].handle, json!([1]), &visitor("w")).0;
    assert_eq!((count("a"), write()), (5, 200));
    let package = azlin_sdt::sitemeta_run::Relay { row_cap: 2, stmts_per_10s: 3, allow_write: false, ..Default::default() };
    relay.set_package_limits(PackageLimits::NONE.and(PackageLimits::of(&package)));
    assert_eq!((count("b"), write()), (2, 403));
    assert_eq!((count("b"), count("b")), (2, 2));
    assert_eq!(ask(&relay, &entries[0].handle, json!([]), &visitor("b")).0, 429);
    relay.set_package_limits(PackageLimits { row_cap: 1_000_000, ..PackageLimits::NONE });
    assert_eq!((count("c"), write()), (5, 200));
}

/// Lifecycle review of f1aafbdd26, row 4: these files are the only copy of the SQL.
#[test]
fn a_new_statement_in_a_folder_leaves_the_ones_that_cannot_run_as_they_are_written() {
    let dir = TempDir::new("folder");
    let add = |sql: &str, name: &str| store::add_to_folder(dir.path(), sql, name, BackendKind::MySql, TEST_SITE_KEY);
    let (own, _) = add("SELECT id FROM orders WHERE user_id = ?", "own").unwrap();
    add("SELECT id FROM posts", "posts").unwrap();
    let list = dir.path().join("statements.toml");
    let text = fs::read_to_string(&list).unwrap().replacen("params = 1", "params = 1\nbind = { 1 = \"sett:user\" }", 1);
    assert!(text.contains("sett:user"));
    fs::write(&list, &text).unwrap();
    let (_, left_out) = add("SELECT id FROM pages", "pages").unwrap();
    assert_eq!(left_out.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["own"]);
    let (now, texts) = (fs::read_to_string(&list).unwrap(), fs::read_to_string(dir.path().join("statements.text.toml")).unwrap());
    assert!(now.contains("bind = { 1 = \"sett:user\" }") && texts.contains("SELECT id FROM orders WHERE user_id = ?"), "{now}\n{texts}");
    assert!(parse_entries(&now, &texts, None).unwrap_err().contains("own"), "the push names it");
    // Repaired by hand, or approved again under its name: it is there once.
    let (again, left_out) = add("SELECT id FROM orders WHERE user_id = ?", "own").unwrap();
    assert!(left_out.is_empty() && again.handle == own.handle);
    let (now, texts) = (fs::read_to_string(&list).unwrap(), fs::read_to_string(dir.path().join("statements.text.toml")).unwrap());
    let names: Vec<String> = parse_entries(&now, &texts, None).unwrap().into_iter().map(|entry| entry.name).collect();
    assert_eq!(names, ["posts", "pages", "own"]);
}

/// Lifecycle review of f1aafbdd26, row 11: from the push to the deploy, and after a rollback, the live version asks for its own statements.
#[test]
fn a_push_keeps_the_statements_of_the_versions_that_are_still_there() {
    let dir = TempDir::new("store");
    let of = |entries: &[&Entry]| store::halves_of(&entries.iter().map(|entry| (*entry).clone()).collect::<Vec<_>>(), BackendKind::MySql);
    let (old, gone, both, new) = (make_entry("SELECT a FROM t", "list", None), make_entry("SELECT b FROM t", "gone", None), make_entry("SELECT c FROM t", "both", None), make_entry("SELECT a, d FROM t", "list", None));
    let first = of(&[&old, &gone, &both]);
    push_statements(dir.path(), first.0.as_bytes(), first.1.as_bytes()).unwrap();
    let second = of(&[&both, &new]);
    let keep = [old.handle.clone(), both.handle.clone(), "unknown".to_string()].into();
    assert_eq!(store::push_keeping(dir.path(), second.0.as_bytes(), second.1.as_bytes(), &keep).unwrap(), (3, 1));
    let mut handles: Vec<String> = store::load_entries(dir.path()).unwrap().into_iter().map(|entry| entry.handle).collect();
    handles.sort();
    let mut expected = vec![both.handle.clone(), new.handle.clone(), old.handle.clone()];
    expected.sort();
    assert_eq!(handles, expected);
    // A push of the same list again, when the old version is gone, takes them away.
    assert_eq!(store::push_keeping(dir.path(), second.0.as_bytes(), second.1.as_bytes(), &std::collections::HashSet::new()).unwrap(), (2, 0));
}
