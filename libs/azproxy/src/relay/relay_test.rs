use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use super::{
    audit::{self, AuditEvent, AuditLog, Decision},
    backend::{parse_backend_url, BackendConfig, BackendKind, BindValue, Column, QueryResult, RelayError, SqlBackend, TlsMode},
    libsql::LibSqlBackend,
    mysql::{scramble_native_password, sha1_digest, MySqlBackend},
    serve_unix_socket,
    store::{approve_statement, disable_statement, enable_statement, list_statements, load_allowlist, load_config, push_statements, relay_config_summary, save_config, secret_read, secret_write, RelayConfig, RelayMode, WritePolicy},
    Relay, RelayRequest, VisitorClaims,
};
use crate::sqlgate::{
    allowlist::{Allowlist, Entry, Rule},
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
        assert_eq!(auth_got, scramble_native_password(expected_pw, &salt).as_slice());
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
        rows,
    };
    log.append(&ev("h1", "AZ_OK", 2), 100).unwrap();
    log.append(&ev("h2", "=SUM(A1:A2)", 3), 101).unwrap();
    log.append(&ev("h3", "AZ_OK", 4), 102).unwrap();

    let rep = audit::verify(&path).unwrap();
    assert_eq!((rep.entries, rep.first_seq, rep.last_seq), (3, 1, 3));

    // JSON and CSV export (including formula injection neutralization).
    let json_text = audit::export_json(&path).unwrap();
    let parsed: Json = serde_json::from_str(&json_text).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 3);
    let csv = audit::export_csv(&path).unwrap();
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
    let rot = AuditLog::open(&rot_path, 300, 3).unwrap();
    let r1 = rot.append(&ev("a1", "AZ_OK", 1), 1).unwrap();
    let r2 = rot.append(&ev("a2", "AZ_OK", 2), 2).unwrap();
    assert_eq!(r2.prev_hash, r1.hash);
    assert!(dir.path().join("rot.jsonl.1").exists());
    let rep1 = audit::verify(&dir.path().join("rot.jsonl.1")).unwrap();
    let rep2 = audit::verify_from(&rot_path, rep1.last_seq + 1, &rep1.head_hash).unwrap();
    assert_eq!(rep2.head_hash, r2.hash);
}

#[test]
fn relay_handles_claims_disabled_row_cap_secret_columns_and_no_raw_sql_in_audit() {
    let dir = TempDir::new("pipeline");
    let audit_path = dir.path().join("audit.jsonl");
    let audit = Arc::new(AuditLog::open(&audit_path, 1024 * 1024, 2).unwrap());

    let own = make_entry("SELECT id, password, api_key FROM orders WHERE user_id = ? AND role = ?", "own_orders", Some(vec![Rule::Set("user.id".into()), Rule::Check("user.role".into())]));
    let handle = own.handle.clone();
    let id = own.id.clone();

    let mut list = Allowlist::new(false, 100);
    list.insert(own).unwrap();

    let mock_result = QueryResult {
        columns: vec![
            Column { name: "id".into(), sql_type: "INT".into() },
            Column { name: "password".into(), sql_type: "TEXT".into() },
            Column { name: "api_key".into(), sql_type: "TEXT".into() },
        ],
        rows: vec![
            vec![BindValue::Int(1), BindValue::Text("secret1".into()), BindValue::Text("key1".into())],
            vec![BindValue::Int(2), BindValue::Text("secret2".into()), BindValue::Text("key2".into())],
        ],
        affected: 0,
        last_insert_id: None,
        truncated: false,
    };
    let backend = MockBackend::new(mock_result);
    let mut cfg = RelayConfig::default();
    cfg.site = "shop.test".into();
    cfg.row_cap = 1;
    cfg.mode = RelayMode::Handles;
    let relay = Relay::new(cfg, list, Arc::clone(&backend) as Arc<dyn SqlBackend>, Some(Arc::clone(&audit)));

    let mut claims = BTreeMap::new();
    claims.insert("user.id".into(), SqlValue::Int(7));
    claims.insert("user.role".into(), SqlValue::Bytes(b"buyer".to_vec()));
    let visitor = VisitorClaims { token: b"tok-a".to_vec(), claims, can_write: false };

    // Raw SQL refused in handles mode.
    let raw_resp = relay.handle_http("POST", "/_azl/sql", &[], br#"{"sql":"SELECT password FROM orders"}"#, &visitor);
    assert_eq!(raw_resp.status, 403);

    // Check claim mismatch refused.
    let bad_bind = json!({ "handle": handle, "args": [999, "admin"] }).to_string();
    let bad_resp = relay.handle_http("POST", "/_azl/sql", &[], bad_bind.as_bytes(), &visitor);
    assert_eq!(bad_resp.status, 403);

    // Valid handle call: Set replaces 999 with 7, row_cap truncates to 1, password & api_key stripped!
    let ok_body = json!({ "handle": handle, "args": [999, "buyer"] }).to_string();
    let ok_resp = relay.handle_http("POST", "/_azl/sql", &[], ok_body.as_bytes(), &visitor);
    assert_eq!(ok_resp.status, 200);
    let parsed: Json = serde_json::from_slice(&ok_resp.body).unwrap();
    assert_eq!(parsed["columns"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["columns"][0]["name"], "id");
    assert_eq!(parsed["rows"], json!([[1]]));
    assert_eq!(parsed["truncated"], json!(true));
    assert_eq!(backend.last_call().unwrap().1, vec![BindValue::Int(7), BindValue::Text("buyer".into())]);

    // Runtime disable blocks immediately.
    relay.disable_statement(&id);
    let dis_resp = relay.handle_http("POST", "/_azl/sql", &[], ok_body.as_bytes(), &visitor);
    assert_eq!(dis_resp.status, 403);

    // Audit log must never contain raw SQL or secret column values.
    let raw_audit = fs::read_to_string(&audit_path).unwrap();
    assert!(!raw_audit.contains("SELECT password"), "raw SQL leaked into audit: {raw_audit}");
    assert!(!raw_audit.contains("secret1"), "secret value leaked into audit: {raw_audit}");
    assert!(raw_audit.contains(&id), "audit should record statement id");
    assert!(audit::verify(&audit_path).is_ok());
}

#[test]
fn relay_result_cache_hit_visitor_scoping_and_write_invalidation() {
    let read_entry = make_entry("SELECT id FROM posts WHERE slug = ?", "post_by_slug", None);
    let write_entry = make_entry("UPDATE posts SET title = ? WHERE id = ?", "update_post", None);
    let (rh, wh) = (read_entry.handle.clone(), write_entry.handle.clone());
    let mut list = Allowlist::new(false, 100);
    list.insert(read_entry).unwrap();
    list.insert(write_entry).unwrap();

    let backend = MockBackend::new(QueryResult {
        columns: vec![Column { name: "id".into(), sql_type: "INT".into() }],
        rows: vec![vec![BindValue::Int(10)]],
        affected: 0,
        last_insert_id: None,
        truncated: false,
    });
    let mut cfg = RelayConfig::default();
    cfg.cache_enabled = true;
    cfg.cache_ttl_s = 60;
    let relay = Relay::new(cfg, list, Arc::clone(&backend) as Arc<dyn SqlBackend>, None);

    let va = VisitorClaims { token: b"visitor-a".to_vec(), ..VisitorClaims::default() };
    let vb = VisitorClaims { token: b"visitor-b".to_vec(), ..VisitorClaims::default() };
    let read_req = RelayRequest { handle: Some(rh.clone()), sql: None, args: vec![BindValue::Text("hello".into())], alias: None };

    let (_, c1) = relay.execute(&read_req, &va).unwrap();
    let (_, c2) = relay.execute(&read_req, &va).unwrap();
    let (_, c3) = relay.execute(&read_req, &vb).unwrap();
    assert!(!c1 && c2 && !c3, "A miss, A hit, B miss due to separate token scope");
    assert_eq!(backend.call_count(), 2);

    // Write touching `posts` invalidates cached reads.
    let write_req = RelayRequest { handle: Some(wh), sql: None, args: vec![BindValue::Text("new".into()), BindValue::Int(10)], alias: None };
    relay.execute(&write_req, &va).unwrap();
    let (_, c4) = relay.execute(&read_req, &va).unwrap();
    assert!(!c4, "read after write must miss cache");
    assert_eq!(backend.call_count(), 4);
}

#[test]
fn relay_burst_queue_returns_503_with_retry_after_on_overflow() {
    let e = make_entry("SELECT id FROM items", "items", None);
    let h = e.handle.clone();
    let mut list = Allowlist::new(false, 100);
    list.insert(e).unwrap();

    let backend = MockBackend::with_delay(QueryResult::empty_ok(0, None), Duration::from_millis(120));
    let mut cfg = RelayConfig::default();
    cfg.max_running = 1;
    cfg.max_read_queue = 0;
    cfg.cache_enabled = false;
    cfg.conns_per_token = 16;
    cfg.stmts_per_10s = 1000;
    let relay = Arc::new(Relay::new(cfg, list, backend, None));

    let r1 = Arc::clone(&relay);
    let h1 = h.clone();
    let t1 = thread::spawn(move || r1.handle_http("POST", "/_azl/sql", &[], json!({ "handle": h1 }).to_string().as_bytes(), &VisitorClaims::anonymous()));
    thread::sleep(Duration::from_millis(20));
    let r2 = relay.handle_http("POST", "/_azl/sql", &[], json!({ "handle": h }).to_string().as_bytes(), &VisitorClaims::anonymous());
    assert_eq!(r2.status, 503);
    assert!(r2.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("retry-after")));
    assert_eq!(t1.join().unwrap().status, 200);
}

#[test]
fn relay_rate_limit_stmts_per_10s_returns_429() {
    let e = make_entry("SELECT id FROM items", "items", None);
    let h = e.handle.clone();
    let mut list = Allowlist::new(false, 100);
    list.insert(e).unwrap();
    let mut cfg = RelayConfig::default();
    cfg.stmts_per_10s = 2;
    cfg.cache_enabled = false;
    let relay = Relay::new(cfg, list, MockBackend::new(QueryResult::empty_ok(0, None)), None);
    let body = json!({ "handle": h }).to_string();
    assert_eq!(relay.handle_http("POST", "/_azl/sql", &[], body.as_bytes(), &VisitorClaims::anonymous()).status, 200);
    assert_eq!(relay.handle_http("POST", "/_azl/sql", &[], body.as_bytes(), &VisitorClaims::anonymous()).status, 200);
    let limited = relay.handle_http("POST", "/_azl/sql", &[], body.as_bytes(), &VisitorClaims::anonymous());
    assert_eq!(limited.status, 429);
    assert!(limited.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("retry-after")));
}

#[test]
fn relay_unlisted_text_mode_allows_select_and_blocks_hard_deny() {
    let mut cfg = RelayConfig::default();
    cfg.mode = RelayMode::Text;
    cfg.who_may_write = WritePolicy::Authenticated;
    let relay = Relay::new(cfg, Allowlist::new(true, 100), MockBackend::new(QueryResult::empty_ok(0, None)), None).with_unlisted_text(true);
    let anon = VisitorClaims::anonymous();
    assert_eq!(relay.handle_http("POST", "/_azl/sql", &[], br#"{"sql":"SELECT id FROM wp_posts WHERE ID = 1"}"#, &anon).status, 200);
    assert_eq!(relay.handle_http("POST", "/_azl/sql", &[], br#"{"sql":"DROP TABLE wp_posts"}"#, &anon).status, 403);
    assert_eq!(relay.handle_http("POST", "/_azl/sql", &[], br#"{"sql":"SELECT 1; DELETE FROM wp_posts"}"#, &anon).status, 403);
    assert_eq!(relay.handle_http("POST", "/_azl/sql", &[], br#"{"sql":"DELETE FROM wp_posts WHERE ID = 1"}"#, &anon).status, 403);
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

    let entry = approve_statement(&relay_dir, "SELECT id FROM users WHERE email = ?", "user_by_email", "main", TEST_SITE_KEY).unwrap();
    let list = load_allowlist(&relay_dir, false, 100).unwrap();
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

#[test]
fn relay_unix_socket_serves_len_prefixed_ndjson_and_http() {
    let dir = TempDir::new("sock");
    let sock_path = dir.path().join("r.sock");
    let e = make_entry("SELECT id FROM items", "items", None);
    let h = e.handle.clone();
    let mut list = Allowlist::new(false, 100);
    list.insert(e).unwrap();
    let relay = Arc::new(Relay::new(RelayConfig::default(), list, MockBackend::new(QueryResult::empty_ok(0, None)), None));
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let sp = sock_path.clone();
    let srv = thread::spawn(move || serve_unix_socket(&sp, relay, stop_srv).unwrap());

    for _ in 0..100 {
        if sock_path.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    let req = json!({ "handle": h }).to_string();

    // 1) 4-byte BE length-prefixed JSON
    {
        let mut s = UnixStream::connect(&sock_path).unwrap();
        s.write_all(&(req.len() as u32).to_be_bytes()).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut len_buf = [0u8; 4];
        s.read_exact(&mut len_buf).unwrap();
        let mut resp_buf = vec![0u8; u32::from_be_bytes(len_buf) as usize];
        s.read_exact(&mut resp_buf).unwrap();
        let v: Json = serde_json::from_slice(&resp_buf).unwrap();
        assert_eq!(v["affected"], json!(0));
    }

    // 2) Newline-delimited JSON
    {
        let mut s = UnixStream::connect(&sock_path).unwrap();
        s.write_all(format!("{req}\n").as_bytes()).unwrap();
        s.flush().unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        let v: Json = serde_json::from_str(&line).unwrap();
        assert_eq!(v["affected"], json!(0));
    }

    // 3) HTTP/1.1 POST /_azl/sql
    {
        let mut s = UnixStream::connect(&sock_path).unwrap();
        let wire = format!("POST /_azl/sql HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{req}", req.len());
        s.write_all(wire.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert!(resp.contains("\"affected\":0"), "{resp}");
    }

    stop.store(true, Ordering::SeqCst);
    srv.join().unwrap();
}
