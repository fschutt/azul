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
    let dialer = Dialer::new("127.0.0.1", port, "real-user", Zeroizing::new("real password".into()), Some("wp"), &TlsMode::Disabled, Duration::from_secs(2)).unwrap();
    let wrote = Arc::clone(wrote);
    Arc::new(Target::new(dialer, false, most, Duration::from_millis(300), Box::new(move |text| wrote.lock().unwrap().push(text.to_string()))))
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
    assert!(at("03 START TRANSACTION") < at("1f ") && at("1f ") < at("03 SET NAMES utf8mb4"), "{seen:?}");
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
    for text in ["GRANT ALL ON *.* TO x", "SELECT 1 INTO OUTFILE '/tmp/x'", "SELECT /*!50000 LOAD_FILE */ ('/etc/passwd')", "load data infile 'x' into table t", "CREATE USER x", "DROP USER x", "CREATE OR REPLACE USER x", "SET GLOBAL x = 1", "SET PASSWORD = 'x'", "/* a */ -- b\nSHUTDOWN"] {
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
