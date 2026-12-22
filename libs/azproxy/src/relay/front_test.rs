use std::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::relay::backend::TlsMode;

const PASSWORD: &str = "the password that the runner gives the app";

/// A database of the tests. It greets, takes any login, and answers: `SELECT` with a row that holds the number of the connection, `ERR`
/// with an error, `CLOSE` by closing, `PROC` with two results, `BIG n` with a value of n bytes, `FILE` with the wish for a file, everything
/// else with an OK. It tells the test each command it gets, as `CONNECTION:COMMAND TEXT`.
struct Db {
    port: u16,
    seen: mpsc::Receiver<String>,
    /// The connection that closes at its next command, as after a restart of the server.
    gone: Arc<AtomicUsize>,
}

fn put(sock: &mut TcpStream, seq: &mut u8, payload: &[u8]) -> io::Result<()> {
    for (n, part) in payload.chunks(WHOLE_PACKET).chain((payload.len() % WHOLE_PACKET == 0 && !payload.is_empty()).then_some(&[][..])).enumerate() {
        let _ = n;
        sock.write_all(&frame(*seq, part))?;
        *seq = seq.wrapping_add(1);
    }
    if payload.is_empty() {
        sock.write_all(&frame(*seq, b""))?;
    }
    Ok(())
}

fn column(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for field in ["def", "wp", "t", "t", name, name] {
        out.push(field.len() as u8);
        out.extend_from_slice(field.as_bytes());
    }
    out.extend_from_slice(&[0x0C, 45, 0, 0xFF, 0, 0, 0, 0xFD, 0, 0, 0, 0, 0]);
    out
}

fn answer(sock: &mut TcpStream, id: usize, last: u8, message: &[u8]) -> io::Result<bool> {
    let eof = |status: u8| vec![0xFE, 0, 0, status, 0];
    let mut seq = last.wrapping_add(1);
    let text = String::from_utf8_lossy(&message[1..]).to_string();
    let mut row = |sock: &mut TcpStream, seq: &mut u8, value: &[u8], end: u8| -> io::Result<()> {
        put(sock, seq, &[1])?;
        put(sock, seq, &column("n"))?;
        put(sock, seq, &eof(2))?;
        let mut cell = vec![0xFD];
        cell.extend_from_slice(&(value.len() as u32).to_le_bytes()[..3]);
        if value.len() >= 1 << 24 {
            cell = vec![0xFE];
            cell.extend_from_slice(&(value.len() as u64).to_le_bytes());
        }
        cell.extend_from_slice(value);
        put(sock, seq, &cell)?;
        put(sock, seq, &eof(end))
    };
    match message[0] {
        COM_QUIT => return Ok(false),
        COM_STMT_CLOSE | COM_STMT_SEND_LONG_DATA => {}
        COM_STMT_PREPARE => {
            put(sock, &mut seq, &[0, 7, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0])?;
            for definitions in [2, 1] {
                for _ in 0..definitions {
                    put(sock, &mut seq, &column("?"))?;
                }
                put(sock, &mut seq, &eof(2))?;
            }
        }
        COM_STATISTICS => put(sock, &mut seq, b"Uptime: 1")?,
        COM_QUERY if text.starts_with("SELECT") => row(sock, &mut seq, id.to_string().as_bytes(), 2)?,
        COM_QUERY if text.starts_with("BIG") => row(sock, &mut seq, &vec![b'x'; text[4..].parse().unwrap()], 2)?,
        COM_QUERY if text.starts_with("WAIT") => {
            thread::sleep(Duration::from_millis(text[5..].parse().unwrap()));
            put(sock, &mut seq, &[0, 0, 0, 2, 0, 0, 0])?;
        }
        COM_QUERY if text == "PROC" => {
            row(sock, &mut seq, b"1", 0x0A)?;
            put(sock, &mut seq, &[0, 0, 0, 2, 0, 0, 0])?;
        }
        COM_QUERY if text == "ERR" => put(sock, &mut seq, &error_packet(1146, "42S02", "Table 'wp.nothing' doesn't exist"))?,
        COM_QUERY if text == "FILE" => put(sock, &mut seq, b"\xFB/etc/passwd")?,
        COM_QUERY if text == "CLOSE" => return Ok(false),
        COM_QUERY if text == "HALF" => {
            put(sock, &mut seq, &[1])?;
            return Ok(false);
        }
        _ => put(sock, &mut seq, &[0, 0, 0, 2, 0, 0, 0])?,
    }
    Ok(true)
}

fn db() -> Db {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, seen) = mpsc::channel();
    let gone = Arc::new(AtomicUsize::new(usize::MAX));
    let closes = Arc::clone(&gone);
    thread::spawn(move || {
        for (id, sock) in listener.incoming().flatten().enumerate() {
            let (tell, closes) = (tell.clone(), Arc::clone(&closes));
            thread::spawn(move || {
                let mut sock = sock;
                let _ = tell.send(format!("{id}:new"));
                sock.write_all(&frame(0, &greeting("11.4.2-MariaDB-test", id as u32, b"12345678901234567890")))?;
                let Some(_) = read_message(&mut sock, 1 << 16)? else { return Ok(()) };
                sock.write_all(&frame(2, &ok_packet()))?;
                while let Some((last, message)) = read_message(&mut sock, 1 << 26)? {
                    if closes.load(Ordering::SeqCst) == id {
                        break;
                    }
                    let _ = tell.send(format!("{id}:{:02x} {}", message[0], String::from_utf8_lossy(&message[1..message.len().min(60)])));
                    if !answer(&mut sock, id, last, &message)? {
                        break;
                    }
                }
                io::Result::Ok(())
            });
        }
    });
    Db { port, seen, gone }
}

struct Rig {
    _dir: TempDir,
    front: Front,
    db: Db,
    wrote: Arc<Mutex<Vec<String>>>,
}

fn rig(most: usize) -> Rig {
    let dir = TempDir::new("front");
    let db = db();
    let wrote = Arc::new(Mutex::new(Vec::new()));
    let front = Front::open(&dir.path().join("relay").join("a.sock"), None, Zeroizing::new(PASSWORD.to_string()), Ok(target(db.port, most, &wrote))).unwrap();
    Rig { _dir: dir, front, db, wrote }
}

fn target(port: u16, most: usize, wrote: &Arc<Mutex<Vec<String>>>) -> Arc<Target> {
    target_as(port, most, wrote, false)
}

fn target_as(port: u16, most: usize, wrote: &Arc<Mutex<Vec<String>>>, read_only: bool) -> Arc<Target> {
    let dialer = Dialer::new("127.0.0.1", port, "real-user", Zeroizing::new("real password".into()), Some("wp"), &TlsMode::Disabled, Duration::from_secs(2)).unwrap();
    let wrote = Arc::clone(wrote);
    Arc::new(Target::new(dialer, read_only, most, Duration::from_millis(300), Box::new(move |text| wrote.lock().unwrap().push(text.to_string()))))
}

/// A client of the app: it signs in and speaks in commands.
struct App {
    stream: UnixStream,
}

/// What an answer was: its packets.
type Packets = Vec<Vec<u8>>;

impl App {
    fn greeted(front: &Front) -> (App, Vec<u8>) {
        let stream = UnixStream::connect(front.socket()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut app = App { stream };
        let hello = read_message(&mut app.stream, 1 << 16).unwrap().unwrap().1;
        (app, hello)
    }

    fn login(front: &Front, user: &str, password: &str, database: Option<&str>, plugin: &str) -> (App, Vec<u8>) {
        let (mut app, hello) = App::greeted(front);
        assert_eq!(hello[0], 10, "{}", String::from_utf8_lossy(&hello));
        let at = hello.iter().position(|byte| *byte == 0).unwrap() + 5;
        let salt = [&hello[at..at + 8], &hello[at + 27..at + 39]].concat();
        let mut flags = CLIENT_PROTOCOL_41 | CLIENT_SECURE_CONNECTION | CLIENT_PLUGIN_AUTH;
        if database.is_some() {
            flags |= CLIENT_CONNECT_WITH_DB;
        }
        let mut reply = flags.to_le_bytes().to_vec();
        reply.extend_from_slice(&[0, 0, 0, 1, UTF8MB4]);
        reply.extend_from_slice(&[0u8; 23]);
        reply.extend_from_slice(user.as_bytes());
        reply.push(0);
        let scramble = native_scramble(password.as_bytes(), &salt);
        let first = if plugin == NATIVE { scramble.clone() } else { vec![9; 32] };
        reply.push(first.len() as u8);
        reply.extend_from_slice(&first);
        if let Some(name) = database {
            reply.extend_from_slice(name.as_bytes());
            reply.push(0);
        }
        reply.extend_from_slice(plugin.as_bytes());
        reply.push(0);
        app.stream.write_all(&frame(1, &reply)).unwrap();
        let mut said = read_message(&mut app.stream, 1 << 16).unwrap().unwrap();
        if said.1[0] == 0xFE {
            assert!(said.1[1..].starts_with(NATIVE.as_bytes()));
            app.stream.write_all(&frame(said.0 + 1, &scramble)).unwrap();
            said = read_message(&mut app.stream, 1 << 16).unwrap().unwrap();
        }
        (app, said.1)
    }

    fn new(front: &Front) -> App {
        let (app, said) = App::login(front, APP_USER, PASSWORD, Some("wp"), NATIVE);
        assert_eq!(said[0], 0, "{}", String::from_utf8_lossy(&said));
        app
    }

    fn send(&mut self, command: u8, text: &[u8]) {
        let whole = [&[command][..], text].concat();
        let mut seq = 0;
        for part in whole.chunks(WHOLE_PACKET) {
            self.stream.write_all(&frame(seq, part)).unwrap();
            seq += 1;
        }
        if whole.len() % WHOLE_PACKET == 0 {
            self.stream.write_all(&frame(seq, b"")).unwrap();
        }
    }

    fn packets(&mut self, count: usize) -> Packets {
        (0..count).map(|_| read_message(&mut self.stream, 1 << 26).unwrap().unwrap().1).collect()
    }

    fn query(&mut self, text: &str, count: usize) -> Packets {
        self.send(COM_QUERY, text.as_bytes());
        self.packets(count)
    }

    /// The number of the database connection behind this one.
    fn connection(&mut self) -> String {
        String::from_utf8_lossy(&self.query("SELECT id", 5)[3][4..]).to_string()
    }
}

fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..200 {
        if check() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("not within two seconds: {what}");
}

#[test]
fn an_app_signs_in_with_its_own_password_and_nobody_else_does() {
    let rig = rig(4);
    let (_, hello) = App::greeted(&rig.front);
    assert!(hello[1..].starts_with(b"11.4.2-MariaDB-test\0"), "the app sees what the database is");
    for (user, password, database, plugin, number) in [
        ("azl", "wrong", Some("wp"), NATIVE, 1045u16),
        ("azl", "", Some("wp"), NATIVE, 1045),
        ("root", PASSWORD, Some("wp"), NATIVE, 1045),
        ("azl", PASSWORD, Some("mysql"), NATIVE, 1044),
        ("azl", "wrong", Some("wp"), "caching_sha2_password", 1045),
    ] {
        let (_, said) = App::login(&rig.front, user, password, database, plugin);
        assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, number), "{user} {database:?}");
        assert!(!String::from_utf8_lossy(&said).contains(PASSWORD));
    }
    for (database, plugin) in [(Some("wp"), NATIVE), (None, NATIVE), (Some("wp"), "caching_sha2_password")] {
        assert_eq!(App::login(&rig.front, "azl", PASSWORD, database, plugin).1[0], 0);
    }
    assert_eq!(rig.front.counts().refused, 4);
    // Bytes that are no sign-in end the connection and nothing more.
    let (mut app, _) = App::greeted(&rig.front);
    app.stream.write_all(&frame(1, b"GET / HTTP/1.1")).unwrap();
    assert_eq!(read_message(&mut app.stream, 1 << 16).unwrap().unwrap().1[0], 0xFF);
    assert!(read_message(&mut app.stream, 1 << 16).unwrap().is_none());
}

#[test]
fn every_kind_of_answer_passes_as_it_is_and_the_connection_stays_one() {
    let rig = rig(4);
    let mut app = App::new(&rig.front);
    let own = app.connection();
    assert_eq!(app.query("SET autocommit=0", 1)[0][0], 0);
    assert_eq!(app.query("ERR", 1)[0], error_packet(1146, "42S02", "Table 'wp.nothing' doesn't exist"), "the app reads the text of an error");
    let two = app.query("PROC", 6);
    assert_eq!(two[5][0], 0, "both results of a procedure");
    app.send(COM_STMT_PREPARE, b"SELECT a FROM t WHERE b = ? AND c = ?");
    let prepared = app.packets(6);
    assert_eq!((prepared[0][1], prepared[3][0], prepared[5][0]), (7, 0xFE, 0xFE));
    app.send(COM_STMT_SEND_LONG_DATA, &[7, 0, 0, 0, 0, 0, b'x']);
    app.send(COM_STMT_EXECUTE, &[7, 0, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(app.packets(1)[0][0], 0);
    app.send(COM_STMT_CLOSE, &[7, 0, 0, 0]);
    app.send(COM_STATISTICS, b"");
    assert_eq!(app.packets(1)[0], b"Uptime: 1");
    app.send(COM_PING, b"");
    assert_eq!(app.packets(1)[0][0], 0);
    app.send(COM_INIT_DB, b"wp");
    assert_eq!(app.packets(1)[0][0], 0);
    assert_eq!(app.connection(), own, "one connection of the app is one of the database");
}

/// A prepared write names its text once and may run many times: each time the answers of its table go.
#[test]
fn a_prepared_write_is_told_each_time_it_runs() {
    let rig = rig(4);
    let mut app = App::new(&rig.front);
    let run = |app: &mut App| {
        app.send(COM_STMT_EXECUTE, &[7, 0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(app.packets(1)[0][0], 0);
    };
    app.send(COM_STMT_PREPARE, b"SELECT a FROM t WHERE b = ? AND c = ?");
    let _ = app.packets(6);
    run(&mut app);
    assert!(rig.wrote.lock().unwrap().is_empty(), "a read is none");
    app.send(COM_STMT_PREPARE, b"/* SELECT */ UPDATE t SET a = ? WHERE b = ?");
    let _ = app.packets(6);
    wait_until("the prepare itself", || rig.wrote.lock().unwrap().len() == 2);
    rig.wrote.lock().unwrap().clear();
    run(&mut app);
    run(&mut app);
    // Told before and after each; the one after may still be on its way when the answer is here.
    wait_until("four", || rig.wrote.lock().unwrap().len() == 4);
    assert!(rig.wrote.lock().unwrap().iter().all(|text| text.contains("UPDATE t")));
    app.send(COM_RESET_CONNECTION, b"");
    assert_eq!(app.packets(1)[0][0], 0);
    run(&mut app);
    app.send(COM_PING, b"");
    let _ = app.packets(1);
    assert_eq!(rig.wrote.lock().unwrap().len(), 4, "after a reset nothing is prepared");
}

/// Review row 7: long posts.
#[test]
fn values_of_many_megabytes_pass_both_ways() {
    let rig = rig(2);
    let mut app = App::new(&rig.front);
    // Exactly one whole packet, and more than one.
    for size in [1 << 20, WHOLE_PACKET - 1, WHOLE_PACKET, (17 << 20) + 3] {
        assert_eq!(app.query(&format!("INSERT INTO t VALUES ('{}')", "y".repeat(size)), 1)[0][0], 0, "{size}");
        let row = &app.query(&format!("BIG {size}"), 5)[3];
        assert_eq!(row.iter().filter(|byte| **byte == b'x').count(), size);
    }
    assert_eq!(app.query("SELECT id", 5).len(), 5);
}

/// Review row 2: what one connection of the app began is never seen by another one.
#[test]
fn a_connection_is_reset_before_the_next_one_of_the_app_gets_it() {
    let rig = rig(1);
    let mut app = App::new(&rig.front);
    let own = app.connection();
    app.query("START TRANSACTION", 1);
    app.send(COM_QUIT, b"");
    let mut seen = Vec::new();
    wait_until("the reset", || {
        seen.extend(rig.db.seen.try_iter());
        seen.iter().filter(|line| line.contains("SET NAMES")).count() == 2
    });
    // The first reset is the one after the front asked for the version.
    let at = |text: &str| seen.iter().rposition(|line| *line == format!("{own}:{text}")).unwrap_or_else(|| panic!("{text}: {seen:?}"));
    assert!(at("03 START TRANSACTION") < at("1f ") && at("1f ") < at("03 SET NAMES utf8mb4 COLLATE utf8mb4_general_ci"), "{seen:?}");
    let mut next = App::new(&rig.front);
    assert_eq!(next.connection(), own, "and then it serves the next one");
    // One is in use and one is the most: the next has to wait, and is told so.
    let (_, said) = App::login(&rig.front, APP_USER, PASSWORD, Some("wp"), NATIVE);
    assert_eq!(u16::from_le_bytes([said[1], said[2]]), 1040, "{}", String::from_utf8_lossy(&said));
    drop(next);
    wait_until("the place is free", || App::login(&rig.front, APP_USER, PASSWORD, Some("wp"), NATIVE).1[0] == 0);
}

/// Review row 17: the database was started again, or ended an idle session.
#[test]
fn a_database_that_goes_away_is_an_error_of_one_statement_and_the_next_connection_works() {
    let rig = rig(4);
    let mut app = App::new(&rig.front);
    // The first command of a connection finds a closed one that had rested: it goes to a new one, and the app sees nothing of it.
    let own = app.connection();
    app.send(COM_QUIT, b"");
    wait_until("it rests", || !rig.front.target().unwrap().pool.lock().unwrap().resting.is_empty());
    rig.db.gone.store(own.parse().unwrap(), Ordering::SeqCst);
    let mut app = App::new(&rig.front);
    assert_ne!(app.connection(), own);
    // A write is not sent twice: it may have run.
    let said = &app.query("CLOSE", 1)[0];
    assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, 2006), "the number a driver knows as gone away");
    assert!(read_message(&mut app.stream, 1 << 16).unwrap().is_none());
    let mut app = App::new(&rig.front);
    assert!(!app.connection().is_empty());
    // An answer that breaks off in the middle is not completed with something else.
    app.send(COM_QUERY, b"HALF");
    assert_eq!(app.packets(1)[0], [1]);
    assert!(read_message(&mut app.stream, 1 << 16).unwrap().is_none());
    // A wish for a file of this machine ends the connection.
    let mut app = App::new(&rig.front);
    app.send(COM_QUERY, b"FILE");
    let mut rest = Vec::new();
    app.stream.read_to_end(&mut rest).unwrap();
    assert!(App::new(&rig.front).connection().parse::<u32>().is_ok());
}

#[test]
fn a_site_without_a_working_database_says_so_to_the_app_and_takes_the_next_one_at_once() {
    let rig = rig(2);
    rig.front.set_target(Err("the secret DB_PASSWORD of wp.example.org is not set".to_string()));
    let (_, said) = App::greeted(&rig.front);
    assert_eq!(said[0], 0xFF);
    assert!(String::from_utf8_lossy(&said).contains("the secret DB_PASSWORD of wp.example.org is not set"));
    let port = { TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    rig.front.set_target(Ok(target(port, 2, &rig.wrote)));
    let (_, said) = App::greeted(&rig.front);
    assert!(String::from_utf8_lossy(&said).contains("nothing listens on 127.0.0.1"), "{}", String::from_utf8_lossy(&said));
    rig.front.set_target(Ok(target(rig.db.port, 2, &rig.wrote)));
    App::new(&rig.front);
}

#[test]
fn what_reaches_out_of_the_database_is_refused_and_the_connection_goes_on() {
    let rig = rig(2);
    let mut app = App::new(&rig.front);
    for text in ["GRANT ALL ON *.* TO x", "SELECT 1 INTO OUTFILE '/tmp/x'", "SELECT /*!50000 LOAD_FILE */ ('/etc/passwd')", "load data infile 'x' into table t", "CREATE USER x", "DROP USER x", "CREATE OR REPLACE USER x", "SET GLOBAL x = 1", "SET @@global.x = 1", "SET PASSWORD = 'x'", "/* a */ -- b\nSHUTDOWN", "USE other", "use `mysql`", "SELECT `load_file` ('/etc/passwd')", "SELECT 1.0INTO OUTFILE '/tmp/x'", "SELECT 2e5INTO DUMPFILE '/tmp/x'", "SELECT /*M!100000 LOAD_FILE */ ('/etc/passwd')"] {
        let said = &app.query(text, 1)[0];
        assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, 1142), "{text}");
    }
    for command in [0x11, 0x1B, 0x04, 0x0C, 0xFE] {
        app.send(command, b"\x00\x00");
        assert_eq!(app.packets(1)[0][0], 0xFF, "{command:#x}");
    }
    app.send(COM_INIT_DB, b"mysql");
    assert_eq!(app.packets(1)[0][0], 0xFF);
    for text in [
        "INSERT INTO t VALUES ('grant into outfile load_file(')",
        "CREATE TABLE user (id int, password varchar(20), role int)",
        "ALTER TABLE t DROP user",
        "DROP TABLE IF EXISTS wp_user",
        "SET NAMES utf8mb4",
        "UPDATE t SET a = \"it\\\"s INTO OUTFILE\", `grant` = 1 # SHUTDOWN",
        "INSERT INTO t (a) VALUES ('x') ON DUPLICATE KEY UPDATE a = 'x'",
        "SET @user = 1",
        "SET @password := 'x', @role = 5",
        "USE wp",
        "use `wp` ;",
        "UPDATE t SET `load_file` = 1.5, b = 2",
        "SET SESSION TRANSACTION READ WRITE",
    ] {
        assert_eq!(app.query(text, 1)[0][0], 0, "{text}");
    }
    assert!(!rig.db.seen.try_iter().any(|line| line.contains("GRANT ALL") || line.contains("OUTFILE '/tmp")), "nothing of it reached the database");
    let wrote = rig.wrote.lock().unwrap().join("\n");
    assert!(wrote.contains("INSERT INTO t") && wrote.contains("DROP TABLE") && !wrote.contains("SET NAMES"), "{wrote}");
}

#[test]
fn the_socket_is_for_the_runner_alone_and_a_new_front_never_removes_the_one_of_another() {
    let dir = TempDir::new("front");
    let socket = dir.path().join("relay").join("a.sock");
    let open = || Front::open(&socket, None, Zeroizing::new(PASSWORD.to_string()), Err("none".to_string()));
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let first = open().unwrap();
    assert_eq!((mode(&socket), mode(socket.parent().unwrap())), (0o600, 0o700));
    assert!(open().err().unwrap().contains("in use"), "one front for a socket");
    // Somebody took the socket away: the front knows, and the next one takes the place.
    fs::remove_file(&socket).unwrap();
    assert!(!first.in_place());
    let second = open().unwrap();
    drop(first);
    assert!(second.in_place() && UnixStream::connect(&socket).is_ok(), "the end of the old one leaves the new one alone");
    drop(second);
    assert!(!socket.exists());
    let group = fs::metadata(dir.path()).unwrap().gid();
    let shared = Front::open(&socket, Some(group), Zeroizing::new(PASSWORD.to_string()), Err("none".to_string())).unwrap();
    assert_eq!((mode(&socket), mode(socket.parent().unwrap())), (0o660, 0o710));
    drop(shared);
}

/// Security review of 978f180c9f, row 2: a reset leaves the database that was chosen last, and at MySQL 8 the character set.
#[test]
fn a_connection_that_rested_is_as_a_new_one() {
    let rig = rig(1);
    let mut app = App::new(&rig.front);
    let own = app.connection();
    app.send(COM_QUIT, b"");
    let mut next = App::new(&rig.front);
    assert_eq!(next.connection(), own, "it is the same connection");
    let seen: Vec<String> = rig.db.seen.try_iter().filter_map(|line| line.strip_prefix(&format!("{own}:")).map(str::to_string)).collect();
    let at = seen.iter().rposition(|line| line == "03 SET NAMES utf8mb4 COLLATE utf8mb4_general_ci").unwrap_or_else(|| panic!("{seen:?}"));
    assert_eq!(seen[at - 1], "02 wp", "its own database is chosen again: {seen:?}");
}

/// Security review of 978f180c9f, row 4: "nobody writes" is a default of the session, and an app can take it away in three ways.
#[test]
fn an_app_of_a_site_that_is_read_only_stays_read_only() {
    let rig = rig(1);
    rig.front.set_target(Ok(target_as(rig.db.port, 1, &rig.wrote, true)));
    let set = || rig.db.seen.try_iter().filter(|line| line.ends_with(" SET SESSION TRANSACTION READ ONLY")).count();
    let mut app = App::new(&rig.front);
    app.connection();
    assert!(set() >= 1, "at the sign-in");
    app.send(COM_RESET_CONNECTION, b"");
    assert_eq!(app.packets(1)[0][0], 0);
    app.connection();
    assert_eq!(set(), 1, "after a reset of the app, before its next statement");
    for text in ["START TRANSACTION READ WRITE", "SET SESSION TRANSACTION READ WRITE", "set transaction_read_only = 0", "SET @@session.tx_read_only=0", "SET STATEMENT tx_read_only=0 FOR DELETE FROM t"] {
        let said = &app.query(text, 1)[0];
        assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, 1142), "{text}");
    }
    app.send(COM_QUIT, b"");
    App::new(&rig.front).connection();
    assert_eq!(set(), 1, "after the reset between two connections of the app");
}

/// Security review of 978f180c9f, row 8: clients without the password took every place, and the app got none.
#[test]
fn clients_that_say_nothing_take_no_place_of_the_app() {
    let rig = rig(4);
    let mut silent: Vec<_> = (0..MAX_CLIENTS + MAX_WAITING).map(|_| App::greeted(&rig.front).0).collect();
    let mut app = App::new(&rig.front);
    assert_eq!(app.query("SELECT id", 5).len(), 5);
    let mut rest = Vec::new();
    assert_eq!(silent[0].stream.read_to_end(&mut rest).unwrap(), 0, "the oldest one went");
    assert!(rig.front.shared.waiting.lock().unwrap().len() <= MAX_WAITING);
    drop(silent);
    wait_until("nobody waits", || rig.front.shared.waiting.lock().unwrap().is_empty());
    assert_eq!(rig.front.counts().open, 1);
}

#[test]
fn the_memory_of_long_commands_is_one_budget_that_comes_back() {
    let rig = rig(1);
    let shared = &rig.front.shared;
    let mut first = Held { shared, bytes: 0 };
    assert!(first.take(MAX_COMMAND) && first.take(MAX_HELD - MAX_COMMAND));
    let mut second = Held { shared, bytes: 0 };
    assert!(!second.take(1));
    let mut app = App::new(&rig.front);
    app.send(COM_QUERY, format!("INSERT INTO t VALUES ('{}')", "y".repeat(LONG_COMMAND)).as_bytes());
    assert_eq!(u16::from_le_bytes(app.packets(1)[0][1..3].try_into().unwrap()), 1041, "no room for a long one");
    assert_eq!(app.query("INSERT INTO t VALUES (1)", 1)[0][0], 0, "and the connection goes on");
    drop((first, second));
    wait_until("the memory is back", || shared.held.load(Ordering::SeqCst) == 0);
    assert_eq!(app.query(&format!("INSERT INTO t VALUES ('{}')", "y".repeat(LONG_COMMAND)), 1)[0][0], 0);
    assert_eq!(app.query("SELECT id", 5).len(), 5);
    wait_until("the memory is back again", || shared.held.load(Ordering::SeqCst) == 0);
}

/// A first command goes to a new connection when the one that rested was closed meanwhile. One that writes may have run, so it does not.
#[test]
fn a_first_command_that_writes_is_never_sent_twice() {
    for (text, again) in [("INSERT INTO t VALUES (1)", false), ("SELECT id", true)] {
        let rig = rig(4);
        let mut app = App::new(&rig.front);
        let own = app.connection();
        app.send(COM_QUIT, b"");
        wait_until("it rests", || !rig.front.target().unwrap().pool.lock().unwrap().resting.is_empty());
        rig.db.gone.store(own.parse().unwrap(), Ordering::SeqCst);
        let _ = rig.db.seen.try_iter().count();
        let mut app = App::new(&rig.front);
        let said = app.query(text, 1).remove(0);
        assert_eq!(said[0] != 0xFF, again, "{text}");
        assert_eq!(rig.db.seen.try_iter().filter(|line| line.ends_with(text)).count(), usize::from(again), "{text}: the closed connection told nothing, so this is the second one");
    }
}

fn real_target(read_only: bool, most: usize) -> Arc<Target> {
    let setting = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: see db_test.rs"));
    let password = fs::read_to_string(setting("AZL_TEST_DB_PASSWORD_FILE")).unwrap();
    let config = crate::relay::backend::DbAddress::parse(crate::relay::backend::BackendKind::MySql, &setting("AZL_TEST_DB")).unwrap().with_secret(Zeroizing::new(password.trim().to_string()), TlsMode::VerifyCa(setting("AZL_TEST_DB_CA").into()), Duration::from_secs(5));
    Arc::new(Target::new(Dialer::of(&config).unwrap(), read_only, most, Duration::from_secs(8), Box::new(|_| {})))
}

/// The answer to one text: OK, the number of an error, or the cells of the rows.
fn say(app: &mut App, text: &str) -> String {
    app.send(COM_QUERY, text.as_bytes());
    let head = app.packets(1).remove(0);
    match head[0] {
        0 => "OK".to_string(),
        0xFF => format!("error {}", u16::from_le_bytes([head[1], head[2]])),
        columns => {
            app.packets(usize::from(columns) + 1);
            let mut rows = Vec::new();
            loop {
                let row = app.packets(1).remove(0);
                if row[0] == 0xFE && row.len() == 5 {
                    return rows.join("; ");
                }
                rows.push(String::from_utf8_lossy(&row).chars().filter(|c| !c.is_control()).collect::<String>());
            }
        }
    }
}

fn real_front(dir: &TempDir, read_only: bool, most: usize) -> Front {
    Front::open(&dir.path().join(format!("{read_only}-{most}")).join("a.sock"), None, Zeroizing::new(PASSWORD.to_string()), Ok(real_target(read_only, most))).unwrap()
}

#[test]
#[ignore = "needs a real database"]
fn real_database_one_page_leaves_nothing_to_the_next_and_a_rested_connection_is_as_a_fresh_one() {
    let dir = TempDir::new("front");
    let front = real_front(&dir, false, 2);
    let ask = "SELECT CONCAT_WS('/', DATABASE(), @@character_set_client, @@collation_connection, @@character_set_results, @@autocommit, @@sql_mode, @@time_zone, IFNULL(@left, 'none'))";
    // The first login takes the connection that rested after the question for the version, the second one is new.
    let (mut rested, mut fresh) = (App::new(&front), App::new(&front));
    assert_ne!(say(&mut rested, "SELECT CONNECTION_ID()"), say(&mut fresh, "SELECT CONNECTION_ID()"));
    let expected = say(&mut fresh, ask);
    assert_eq!(say(&mut rested, ask), expected);
    assert_eq!(say(&mut rested, "USE information_schema"), "error 1142");
    // The one way round the refusal that a server may have: the next page is safe all the same.
    say(&mut rested, "PREPARE s FROM 'USE information_schema'");
    say(&mut rested, "EXECUTE s");
    assert_eq!(say(&mut rested, "SET @left = 'behind', SESSION sql_mode='', SESSION time_zone='+05:00', autocommit=0"), "OK");
    rested.send(COM_QUIT, b"");
    fresh.send(COM_QUIT, b"");
    wait_until("both rest", || front.target().unwrap().pool.lock().unwrap().resting.len() == 2);
    for _ in 0..2 {
        assert_eq!(say(&mut App::new(&front), ask), expected);
    }
}

#[test]
#[ignore = "needs a real database"]
fn real_database_an_app_of_a_site_that_is_read_only_writes_in_no_way() {
    let dir = TempDir::new("front");
    let own = real_front(&dir, false, 1);
    let mut owner = App::new(&own);
    say(&mut owner, "DROP TABLE IF EXISTS azl_ro");
    assert_eq!(say(&mut owner, "CREATE TABLE azl_ro (a INT)"), "OK");
    let front = real_front(&dir, true, 1);
    let mut app = App::new(&front);
    let insert = "INSERT INTO azl_ro VALUES (1)";
    assert_eq!(say(&mut app, insert), "error 1792");
    for way in ["START TRANSACTION READ WRITE", "SET SESSION TRANSACTION READ WRITE", "SET TRANSACTION READ WRITE", "SET SESSION transaction_read_only=0"] {
        assert_eq!((say(&mut app, way).as_str(), say(&mut app, insert).as_str()), ("error 1142", "error 1792"), "{way}");
    }
    app.send(COM_RESET_CONNECTION, b"");
    assert_eq!(app.packets(1)[0][0], 0);
    assert_eq!(say(&mut app, insert), "error 1792");
    app.send(COM_QUIT, b"");
    let mut app = App::new(&front);
    assert_eq!(say(&mut app, insert), "error 1792");
    assert_eq!(say(&mut owner, "SELECT COUNT(*) FROM azl_ro"), "0");
    say(&mut owner, "DROP TABLE azl_ro");
}

/// Lifecycle review of f1aafbdd26, row 8: an upgrade or a job may wait for its database longer than a minute.
#[test]
fn a_long_statement_is_waited_for_while_it_runs_and_while_the_app_is_there() {
    let patient = |port: u16, wrote: &Arc<Mutex<Vec<String>>>, most: u64| {
        let dialer = Dialer::new("127.0.0.1", port, "u", Zeroizing::new("p".into()), Some("wp"), &TlsMode::Disabled, Duration::from_millis(500)).unwrap();
        let wrote = Arc::clone(wrote);
        Arc::new(Target::new(dialer, false, 1, Duration::from_millis(100), Box::new(move |text| wrote.lock().unwrap().push(text.to_string()))).patient(Patience { look: Duration::from_millis(20), ask: Duration::from_millis(100), most: Duration::from_millis(most) }))
    };
    let rig = rig(1);
    let target = patient(rig.db.port, &rig.wrote, 60_000);
    rig.front.set_target(Ok(Arc::clone(&target)));
    let mut app = App::new(&rig.front);
    assert_eq!(app.query("WAIT 900", 1)[0][0], 0);
    assert!(rig.db.seen.try_iter().filter(|line| line.contains("processlist")).count() >= 2, "the database was asked meanwhile");
    assert_eq!(app.query("SELECT id", 5).len(), 5);
    // The one place is taken by a statement: that says nothing against the database.
    app.send(COM_QUERY, b"WAIT 700");
    thread::sleep(Duration::from_millis(50));
    assert!(target.check().is_ok());
    assert_eq!(app.packets(1)[0][0], 0);
    // The app leaves in the middle: its place is free long before the statement ends.
    app.send(COM_QUERY, b"WAIT 5000");
    thread::sleep(Duration::from_millis(50));
    drop(app);
    let started = Instant::now();
    wait_until("the place is free", || target.pool.lock().unwrap().in_use == 0);
    assert!(started.elapsed() < Duration::from_secs(2));
    // There is an end to it.
    rig.front.set_target(Ok(patient(rig.db.port, &rig.wrote, 300)));
    let mut app = App::new(&rig.front);
    let said = app.query("WAIT 3000", 1).remove(0);
    assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, 2006));
}

#[test]
#[ignore = "needs a real database"]
fn real_database_says_whether_a_silent_statement_still_runs() {
    let dir = TempDir::new("front");
    let Ok(target) = Arc::try_unwrap(real_target(false, 2)) else { panic!() };
    let target = Arc::new(target.patient(Patience { look: Duration::from_millis(100), ask: Duration::from_millis(500), most: Duration::from_secs(60) }));
    let front = Front::open(&dir.path().join("p").join("a.sock"), None, Zeroizing::new(PASSWORD.to_string()), Ok(Arc::clone(&target))).unwrap();
    let mut app = App::new(&front);
    assert_eq!(say(&mut app, "SELECT SLEEP(3)").trim_start_matches(|c: char| !c.is_ascii_digit()), "0");
    let number: u32 = say(&mut app, "SELECT CONNECTION_ID()").chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap();
    assert!(target.still_runs(number));
    assert!(!target.still_runs(u32::MAX - 7), "nobody has this number");
}

/// Second security look, A: a command without an answer that is thrown away gets none. The app would read it as the answer to the next one.
#[test]
fn a_long_part_that_finds_no_room_ends_the_connection_without_a_word() {
    let rig = rig(1);
    let shared = &rig.front.shared;
    let mut full = Held { shared, bytes: 0 };
    full.take(MAX_HELD);
    for size in [LONG_COMMAND + 1, WHOLE_PACKET + 5] {
        let mut app = App::new(&rig.front);
        app.send(COM_STMT_SEND_LONG_DATA, &vec![1u8; size]);
        let mut rest = Vec::new();
        let _ = app.stream.read_to_end(&mut rest);
        assert!(rest.is_empty(), "{size}: {rest:?}");
        // A command that has an answer gets it, and the connection goes on.
        let mut app = App::new(&rig.front);
        app.send(COM_QUERY, &vec![b'x'; size]);
        assert_eq!(u16::from_le_bytes(app.packets(1)[0][1..3].try_into().unwrap()), 1041, "{size}");
        assert_eq!(app.query("SELECT id", 5).len(), 5, "{size}");
    }
}
