use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use azul_storage::testing::TempDir;
use rustls::{pki_types::PrivateKeyDer, ServerConfig, ServerConnection, StreamOwned as Owned};
use zeroize::Zeroizing;

use super::*;
use crate::pki;

/// What the server of these tests answers to one command.
struct Reply {
    packets: Vec<Vec<u8>>,
    /// Added to the number of each packet: an answer that is out of order.
    shift: u8,
}

impl From<Vec<Vec<u8>>> for Reply {
    fn from(packets: Vec<Vec<u8>>) -> Reply {
        Reply { packets, shift: 0 }
    }
}

const OK: [u8; 7] = [0x00, 0, 0, 2, 0, 0, 0];
const EOF: [u8; 5] = [0xFE, 0, 0, 2, 0];

fn error_of(code: u16, text: &str) -> Vec<Vec<u8>> {
    vec![[&[0xFF][..], &code.to_le_bytes(), b"#42000", text.as_bytes()].concat()]
}

fn column(name: &str, col_type: u8, decimals: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for field in ["def", "db", "t", "t", name, name] {
        out.push(field.len() as u8);
        out.extend_from_slice(field.as_bytes());
    }
    out.extend_from_slice(&[0x0C, 45, 0, 128, 0, 0, 0, col_type, 0, 0, decimals, 0, 0]);
    out
}

/// One row with one text.
fn one_text(text: &str) -> Vec<Vec<u8>> {
    vec![vec![1], column("a", MYSQL_TYPE_VAR_STRING, 0), EOF.to_vec(), [&[text.len() as u8][..], text.as_bytes()].concat(), EOF.to_vec()]
}

/// Rows of texts.
fn texts(rows: &[&[&str]]) -> Vec<Vec<u8>> {
    let mut packets = vec![vec![rows[0].len() as u8]];
    packets.extend(rows[0].iter().map(|_| column("a", MYSQL_TYPE_VAR_STRING, 0)));
    packets.push(EOF.to_vec());
    packets.extend(rows.iter().map(|row| row.iter().flat_map(|cell| [&[cell.len() as u8][..], cell.as_bytes()].concat()).collect()));
    packets.push(EOF.to_vec());
    packets
}

/// What a server says to the commands of a session; `mode` is its sql_mode.
fn usual(mode: &str, command: &[u8]) -> Vec<Vec<u8>> {
    match command[0] {
        COM_QUERY if command[1..].starts_with(b"SELECT @@SESSION.sql_mode") => one_text(mode),
        COM_STMT_PREPARE => {
            let marks = command.iter().filter(|byte| **byte == b'?').count();
            let mut packets = vec![vec![0x00, 1, 0, 0, 0, 0, 0, marks as u8, 0, 0, 0, 0]];
            packets.extend((0..marks).map(|_| column("?", MYSQL_TYPE_VAR_STRING, 0)));
            if marks > 0 {
                packets.push(EOF.to_vec());
            }
            packets
        }
        COM_STMT_CLOSE => Vec::new(),
        _ => vec![OK.to_vec()],
    }
}

fn send(io: &mut impl Write, seq: u8, payload: &[u8]) -> io::Result<()> {
    let size = (payload.len() as u32).to_le_bytes();
    io.write_all(&[&[size[0], size[1], size[2], seq][..], payload].concat())?;
    io.flush()
}

fn receive(io: &mut impl Read) -> Option<(u8, Vec<u8>)> {
    let mut head = [0u8; 4];
    io.read_exact(&mut head).ok()?;
    let mut body = vec![0u8; usize::from(head[0]) | usize::from(head[1]) << 8 | usize::from(head[2]) << 16];
    io.read_exact(&mut body).ok()?;
    Some((head[3], body))
}

fn greeting(tls: bool) -> Vec<u8> {
    greeting_for(tls, "mysql_native_password")
}

fn greeting_for(tls: bool, plugin: &str) -> Vec<u8> {
    let caps: u32 = (1 << 9) | (1 << 15) | (1 << 19) | if tls { 1 << 11 } else { 0 };
    let caps = caps.to_le_bytes();
    [&[10][..], b"8.0.36-mock\0\x01\0\0\012345678\0", &caps[..2], &[45, 2, 0], &caps[2..], &[21], &[0u8; 10], b"abcdefghijkl\0", plugin.as_bytes(), b"\0"].concat()
}

struct FakeDb {
    port: u16,
    /// The commands, each as its text with the number of the command before it.
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl FakeDb {
    /// A server for any number of connections, with TLS when it has a certificate.
    fn start(tls: Option<Arc<ServerConfig>>, answer: impl Fn(&[u8]) -> Reply + Send + Sync + 'static) -> FakeDb {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (kept, answer) = (Arc::clone(&seen), Arc::new(answer));
        thread::spawn(move || {
            for sock in listener.incoming().flatten() {
                let (kept, answer, tls) = (Arc::clone(&kept), Arc::clone(&answer), tls.clone());
                thread::spawn(move || {
                    let mut sock = sock;
                    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                    if send(&mut sock, 0, &greeting(tls.is_some())).is_err() {
                        return;
                    }
                    match tls {
                        Some(config) => {
                            if receive(&mut sock).is_some() {
                                serve(&mut Owned::new(ServerConnection::new(config).unwrap(), sock), &kept, &*answer);
                            }
                        }
                        None => serve(&mut sock, &kept, &*answer),
                    }
                });
            }
        });
        FakeDb { port, seen }
    }

    fn open(&self, rules: SessionRules) -> Result<MySqlBackend, RelayError> {
        MySqlBackend::open(&Dialer::new("127.0.0.1", self.port, "app", Zeroizing::new("pw".into()), None, &TlsMode::Disabled, Duration::from_secs(3))?, rules)
    }

    /// The commands after the login, as text.
    fn commands(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|command| format!("{:02x} {}", command[0], String::from_utf8_lossy(&command[1..]))).collect()
    }
}

fn serve(io: &mut (impl Read + Write), kept: &Mutex<Vec<Vec<u8>>>, answer: &(dyn Fn(&[u8]) -> Reply + Send + Sync)) {
    let Some((seq, login)) = receive(io) else { return };
    kept.lock().unwrap().push([b"L", &login[..]].concat());
    if send(io, seq.wrapping_add(1), &OK).is_err() {
        return;
    }
    while let Some((_, command)) = receive(io) {
        kept.lock().unwrap().push(command.clone());
        let reply = answer(&command);
        for (n, packet) in reply.packets.iter().enumerate() {
            if send(io, (n as u8).wrapping_add(1 + reply.shift), packet).is_err() {
                return;
            }
        }
    }
}

const RULES: SessionRules = SessionRules { read_only: false, visitors: true, row_limit: 100 };

fn in_kind(db: &MySqlBackend, kind: Kind, sql: &str, args: &[BindValue]) -> Result<QueryResult, RelayError> {
    let claims = std::collections::BTreeMap::new();
    let behind = std::sync::atomic::AtomicBool::new(false);
    db.execute_in(&ExecCtx { kind, handle: None, scope: b"", claims: &claims, behind: &behind }, sql, args, 100)
}

/// Review of 5b4944d2ad, rows 3, 4 and 14.
#[test]
fn the_session_is_strict_commits_by_itself_and_writes_only_for_a_statement_that_is_approved_as_a_write() {
    let db = FakeDb::start(None, |command| usual("ANSI_QUOTES,NO_ZERO_DATE,ANSI,NO_BACKSLASH_ESCAPES", command).into());
    let session = db.open(RULES).unwrap();
    in_kind(&session, Kind::Read, "SELECT 1", &[]).unwrap();
    in_kind(&session, Kind::Write, "DELETE FROM a", &[]).unwrap();
    in_kind(&session, Kind::Write, "DELETE FROM b", &[]).unwrap();
    in_kind(&session, Kind::Read, "SELECT 2", &[]).unwrap();
    let commands = db.commands();
    let settings = commands.iter().find(|command| command.contains("sql_mode='")).unwrap();
    assert_eq!(settings, "03 SET SESSION autocommit=1, SESSION sql_mode='NO_ZERO_DATE,STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION', SESSION sql_select_limit=101");
    let from = commands.iter().position(|command| command.contains("READ ONLY")).unwrap();
    assert_eq!(commands[from..], ["03 SET SESSION TRANSACTION READ ONLY", "03 SELECT 1", "03 SET SESSION TRANSACTION READ WRITE", "03 DELETE FROM a", "03 DELETE FROM b", "03 SET SESSION TRANSACTION READ ONLY", "03 SELECT 2"]);

    let db = FakeDb::start(None, |command| usual("", command).into());
    let session = db.open(SessionRules { read_only: true, ..RULES }).unwrap();
    in_kind(&session, Kind::Write, "DELETE FROM a", &[]).unwrap();
    assert!(!db.commands().iter().any(|command| command.contains("READ WRITE")), "nobody writes here");

    // A server that does not take the setting gets no statement.
    let db = FakeDb::start(None, |command| if command.ends_with(b"READ ONLY") { error_of(1193, "Unknown system variable").into() } else { usual("", command).into() });
    assert!(db.open(RULES).is_err());
    assert_eq!(visitor_mode("STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION"), "STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION");
    assert_eq!(visitor_mode("A',x='1,ORACLE"), "STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION", "nothing of the server gets out of the quotes");
}

#[test]
fn a_value_has_the_type_on_the_wire_that_keeps_it() {
    let db = FakeDb::start(None, |command| usual("", command).into());
    let session = db.open(RULES).unwrap();
    let long = "12345678901234567.89";
    in_kind(&session, Kind::Read, "SELECT ?, ?, ?", &[BindValue::Decimal(long.into()), BindValue::Text("0".into()), BindValue::Int(5)]).unwrap();
    let seen = db.seen.lock().unwrap();
    let sent = seen.iter().find(|command| command[0] == COM_STMT_EXECUTE).unwrap();
    let mut expected = vec![0, 1, MYSQL_TYPE_NEWDECIMAL, 0, MYSQL_TYPE_VAR_STRING, 0, MYSQL_TYPE_LONGLONG, 0, long.len() as u8];
    expected.extend_from_slice(long.as_bytes());
    expected.extend_from_slice(&[1, b'0', 5, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(sent[10..], expected);
}

/// Review of 5b4944d2ad, row 12.
#[test]
fn the_database_reads_a_statement_without_running_it() {
    let db = FakeDb::start(None, |command| if command[0] == COM_STMT_PREPARE && command.ends_with(b"SEPARATOR ?)") { error_of(1064, "You have an error in your SQL syntax").into() } else { usual("", command).into() });
    let session = db.open(RULES).unwrap();
    assert_eq!(session.prepare("SELECT GROUP_CONCAT(a SEPARATOR ?)").unwrap_err(), RelayError::Backend("MySQL error 1064: You have an error in your SQL syntax".into()));
    assert!(session.reusable());
    session.prepare("SELECT a FROM t WHERE b = ?").unwrap();
    assert!(session.reusable());
    in_kind(&session, Kind::Read, "SELECT 1", &[]).unwrap();
    let commands = db.commands();
    assert!(!commands.iter().any(|command| command.starts_with("17")) && commands.iter().any(|command| command.starts_with("19")), "nothing ran, and nothing stays prepared: {commands:?}");
}

#[test]
fn an_answer_out_of_order_or_over_the_cap_of_its_bytes_ends_the_connection() {
    let db = FakeDb::start(None, |command| Reply { packets: usual("", command), shift: u8::from(command.ends_with(b"SELECT 1")) });
    let session = db.open(RULES).unwrap();
    let error = session.execute("SELECT 1", &[], 10).unwrap_err();
    assert!(matches!(&error, RelayError::Protocol(why) if why.contains("out of order")), "{error}");
    assert!(!session.reusable());

    let db = FakeDb::start(None, |command| {
        if !command.ends_with(b"SELECT big") {
            return usual("", command).into();
        }
        let mut packets = vec![vec![1], column("a", MYSQL_TYPE_VAR_STRING, 0), EOF.to_vec()];
        let row = [&[0xFD, 0, 0, 0x10][..], &vec![b'x'; 1 << 20]].concat();
        packets.extend((0..18).map(|_| row.clone()));
        packets.push(EOF.to_vec());
        packets.into()
    });
    let session = db.open(RULES).unwrap();
    let error = session.execute("SELECT big", &[], 1000).unwrap_err();
    assert!(matches!(&error, RelayError::Protocol(why) if why.contains("cap of its bytes")), "{error}");
}

/// A row can start with the byte that also starts the end of all rows: then it is a whole packet long.
#[test]
fn a_very_long_row_is_not_taken_for_the_end() {
    let mut row = vec![0u8; MAX_PACKET_LEN];
    row[0] = 0xFE;
    assert!(!is_eof_packet(&row, true));
    assert!(is_eof_packet(&[0xFE, 0, 0, 2, 0, 0, 0], true) && is_eof_packet(&EOF, false) && !is_eof_packet(&row[..9], false));
}

/// A server that sends `first`, and then for three seconds one byte every 50 ms.
fn slow(first: Vec<u8>, then: Vec<u8>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (port, thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let _ = sock.write_all(&first);
        if !then.is_empty() {
            // The wish for TLS, then the start of a record.
            let _ = receive(&mut sock);
            let _ = sock.write_all(&then);
        }
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(3) && sock.write_all(&[0]).is_ok() {
            thread::sleep(Duration::from_millis(50));
        }
    }))
}

/// Review rows 18 and 19: a server that never ends holds a connection for the time of one statement, before TLS, in its handshake and after.
#[test]
fn a_server_that_sends_a_byte_now_and_then_is_left_when_the_time_is_over() {
    let dir = TempDir::new("relay-mysql");
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, pki::make(&["localhost"], pki::LONG, 1).chain_pem).unwrap();
    // A packet of 5000 bytes with the right number, and a TLS record of 16384 bytes: neither is wrong, both are slow.
    let hello = greeting(true);
    let hello = [&[hello.len() as u8, 0, 0, 0][..], &hello].concat();
    for (first, then, tls) in [(vec![0x88, 0x13, 0, 0, 10], Vec::new(), TlsMode::Disabled), (hello, vec![22, 3, 3, 0x40, 0], TlsMode::VerifyCa(ca))] {
        let (port, server) = slow(first, then);
        let started = Instant::now();
        let error = MySqlBackend::connect("127.0.0.1", port, "app", Zeroizing::new("x".into()), None, &tls, Duration::from_millis(400)).unwrap_err();
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(350) && took < Duration::from_secs(2), "{took:?}: {error}");
        assert!(matches!(&error, RelayError::Timeout(_)) || error.to_string().contains("does not answer the TLS handshake"), "{error}");
        server.join().unwrap();
    }
}

fn server_config(pki: &pki::Pki) -> Arc<ServerConfig> {
    let chain = CertificateDer::pem_slice_iter(&pki.chain_pem).map(Result::unwrap).collect();
    let key = PrivateKeyDer::from_pem_slice(&pki.key_pem).unwrap();
    Arc::new(ServerConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider())).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(chain, key).unwrap())
}

#[test]
fn the_certificate_of_the_database_is_checked_by_the_authority_that_was_given_and_nothing_goes_out_before() {
    let dir = TempDir::new("relay-mysql");
    let (own, other) = (pki::make(&["localhost"], pki::LONG, 1), pki::make(&["localhost"], pki::LONG, 7));
    let trust = |name: &str, pki: &pki::Pki| {
        let path = dir.path().join(name);
        std::fs::write(&path, pki.chain_pem.clone()).unwrap();
        TlsMode::VerifyCa(path)
    };
    let connect = |db: &FakeDb, host: &str, tls: &TlsMode| MySqlBackend::connect(host, db.port, "app", Zeroizing::new("x".into()), None, tls, Duration::from_secs(5)).map(|_| ());
    let db = FakeDb::start(Some(server_config(&own)), |command| usual("", command).into());
    let error = connect(&db, "localhost", &trust("other.pem", &other)).unwrap_err();
    assert!(matches!(&error, RelayError::Tls(_)), "{error}");
    let error = connect(&db, "127.0.0.1", &trust("own.pem", &own)).unwrap_err();
    assert!(error.to_string().contains("another name"), "{error}");
    assert!(db.seen.lock().unwrap().is_empty(), "no login was sent");
    connect(&db, "localhost", &trust("own.pem", &own)).unwrap();
    assert_eq!(db.seen.lock().unwrap().iter().filter(|command| command[0] == b'L').count(), 1);

    let plain = FakeDb::start(None, |command| usual("", command).into());
    let error = connect(&plain, "localhost", &trust("own.pem", &own)).unwrap_err();
    assert!(error.to_string().contains("offers no TLS"), "{error}");
    assert!(plain.seen.lock().unwrap().is_empty());
}

/// Review of 5b4944d2ad, row 17: the binary form of a value reads as its text form does.
#[test]
fn a_float_and_a_time_are_the_same_in_both_forms() {
    let read = |col_type: u8, decimals: u8, bytes: &[u8]| {
        let col = ColumnDef { name: "a".into(), org_name: "a".into(), col_type, flags: 0, decimals };
        let mut pos = 0;
        let value = decode_binary_cell(&col, bytes, &mut pos).unwrap();
        assert_eq!(pos, bytes.len());
        value
    };
    let text = |text: &str| BindValue::Text(text.into());
    assert_eq!(read(MYSQL_TYPE_FLOAT, 31, &1.1f32.to_le_bytes()), BindValue::Float(1.1));
    assert_eq!(read(MYSQL_TYPE_FLOAT, 31, &(-0.25f32).to_le_bytes()), BindValue::Float(-0.25));
    let day = [0xEA, 0x07, 3, 4];
    let noon = [&[7][..], &day, &[12, 5, 6]].concat();
    let part = [&[11][..], &day, &[12, 5, 6], &120_000u32.to_le_bytes()].concat();
    assert_eq!(read(MYSQL_TYPE_DATETIME, 0, &noon), text("2026-03-04 12:05:06"));
    assert_eq!(read(MYSQL_TYPE_DATETIME, 3, &noon), text("2026-03-04 12:05:06.000"));
    assert_eq!(read(MYSQL_TYPE_DATETIME, 3, &part), text("2026-03-04 12:05:06.120"));
    assert_eq!(read(MYSQL_TYPE_DATETIME, 31, &part), text("2026-03-04 12:05:06.120000"));
    assert_eq!(read(MYSQL_TYPE_DATETIME, 3, &[0]), text("0000-00-00 00:00:00.000"));
    assert_eq!(read(MYSQL_TYPE_DATE, 0, &[&[4][..], &day].concat()), text("2026-03-04"));
    assert_eq!(read(MYSQL_TYPE_TIME, 2, &[8, 1, 1, 0, 0, 0, 2, 3, 4]), text("-26:03:04.00"));
    assert_eq!(read(MYSQL_TYPE_TIME, 0, &[0]), text("00:00:00"));
}

/// A server of one connection: it sends `first`, reads one message, sends `then`, and gives everything that came after it.
fn one_talk(first: Vec<u8>, then: Vec<u8>) -> (u16, thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (port, thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = sock.write_all(&first);
        let Some((seq, _)) = receive(&mut sock) else { return Vec::new() };
        if !then.is_empty() {
            let _ = send(&mut sock, seq + 1, &then);
        }
        let mut rest = Vec::new();
        let _ = sock.read_to_end(&mut rest);
        rest
    }))
}

/// MySQL 8 asks for the password itself when it does not know its digest: it goes out under TLS, and without it never.
#[test]
fn the_password_itself_is_not_sent_without_tls() {
    let hello = greeting_for(false, "caching_sha2_password");
    let (port, server) = one_talk([&[hello.len() as u8, 0, 0, 0][..], &hello].concat(), vec![1, 4]);
    let error = MySqlBackend::connect("127.0.0.1", port, "app", Zeroizing::new("the-password".into()), None, &TlsMode::Disabled, Duration::from_secs(2)).unwrap_err();
    assert!(matches!(&error, RelayError::Tls(why) if why.contains("requires TLS")), "{error}");
    assert_eq!(server.join().unwrap(), b"", "nothing followed");
}

/// What a third party puts in front of the handshake would count as said by the database under TLS.
#[test]
fn bytes_before_the_handshake_end_the_connection() {
    let dir = TempDir::new("relay-mysql");
    let ca = dir.path().join("ca.pem");
    std::fs::write(&ca, pki::make(&["localhost"], pki::LONG, 1).chain_pem).unwrap();
    let hello = greeting(true);
    let first = [&[hello.len() as u8, 0, 0, 0][..], &hello, &[7, 0, 0, 2], &OK].concat();
    let (port, server) = one_talk(first, Vec::new());
    let error = MySqlBackend::connect("localhost", port, "app", Zeroizing::new("x".into()), None, &TlsMode::VerifyCa(ca), Duration::from_secs(2)).unwrap_err();
    assert!(matches!(&error, RelayError::Protocol(why) if why.contains("before the TLS handshake")), "{error}");
    server.join().unwrap();
}

/// A server that takes `READ ONLY` and writes all the same (TiDB) runs the statements of visitors for a user who may only read, and for
/// nobody else. The greeting of these tests is one of MySQL: a gateway may greet in another name.
#[test]
fn a_server_that_does_not_keep_read_only_runs_nothing_of_visitors_for_a_user_who_may_write() {
    let grants = Arc::new(Mutex::new("GRANT ALL PRIVILEGES ON `wp`.* TO 'u'@'%'"));
    let now = Arc::clone(&grants);
    let db = FakeDb::start(None, move |command| {
        match &command[1..] {
            text if text.starts_with(b"SELECT @@SESSION.sql_mode") => texts(&[&["", "8.0.11-TiDB-v8.5.8", "TiDB Server"]]),
            text if text.starts_with(b"SHOW GRANTS") => texts(&[&[*now.lock().unwrap()]]),
            _ => usual("", command),
        }
        .into()
    });
    for read_only in [true, false] {
        let error = db.open(SessionRules { read_only, ..RULES }).unwrap_err();
        assert!(matches!(&error, RelayError::BadConfig(why) if why.contains("SELECT alone; this one has: GRANT ALL PRIVILEGES ON `wp`.*")), "{error}");
        assert!(!error.is_connection_error());
        // Statements of our own write nothing by themselves, and need no wall.
        assert!(db.open(SessionRules { read_only, visitors: false, ..RULES }).is_ok());
    }
    *grants.lock().unwrap() = "GRANT SELECT ON `wp`.* TO 'u'@'%'";
    let session = db.open(RULES).unwrap();
    in_kind(&session, Kind::Read, "SELECT 1", &[]).unwrap();
    // The rights changed: the connection that is there finds out by itself.
    *grants.lock().unwrap() = "GRANT SELECT,DELETE ON `wp`.* TO 'u'@'%'";
    in_kind(&session, Kind::Read, "SELECT 2", &[]).unwrap();
    session.conn.lock().unwrap().looked = Instant::now().checked_sub(RIGHTS_AGAIN).unwrap();
    for _ in 0..2 {
        assert!(in_kind(&session, Kind::Read, "SELECT 3", &[]).unwrap_err().to_string().contains("GRANT SELECT,DELETE"));
    }
    let commands = db.commands();
    assert!(!commands.iter().any(|command| command.contains("READ ONLY") || command.contains("SELECT 3")), "{commands:?}");
    assert!(commands.iter().any(|command| command == "03 SELECT 2"));
}

/// The app chooses the character set of its session. The name of a database that is not UTF-8 there must not take the line with the right to
/// write out of the list.
#[test]
fn a_right_on_a_database_whose_name_is_no_utf8_counts() {
    let db = FakeDb::start(None, |command| {
        match &command[1..] {
            text if text.starts_with(b"SELECT @@SESSION.sql_mode") => texts(&[&["", "8.0.11-TiDB-v8.5.8", "TiDB Server"]]),
            text if text.starts_with(b"SHOW GRANTS") => {
                let mut packets = texts(&[&["GRANT USAGE ON *.* TO 'u'@'%'"]]);
                let grant = b"GRANT ALL PRIVILEGES ON `\xd6\xd0`.* TO 'u'@'%'";
                packets.insert(4, [&[grant.len() as u8][..], grant].concat());
                packets
            }
            _ => usual("", command),
        }
        .into()
    });
    assert!(matches!(db.open(RULES), Err(RelayError::BadConfig(_))));
    let dialer = Dialer::new("127.0.0.1", db.port, "app", Zeroizing::new("pw".into()), None, &TlsMode::Disabled, Duration::from_secs(3)).unwrap();
    assert!(matches!(dialer.dial(OWN_LOGIN).unwrap().has_reading_rights(), Err(RelayError::BadConfig(_))));
}

/// The password of a site's database, and of the mail server of its visitors, goes over this configuration.
#[test]
fn it_follows_what_the_person_has_blocked() {
    azlin_trust::testing::follows_the_shared_config(module_path!(), "it_follows_what_the_person_has_blocked", || {
        match build_tls_config(&TlsMode::VerifySystem, "db.example", "a test") {
            // a machine without a bundle of roots says so
            Err(RelayError::Tls(why)) => !why.contains("nowhere.pem"),
            other => other.is_ok(),
        }
    });
}
