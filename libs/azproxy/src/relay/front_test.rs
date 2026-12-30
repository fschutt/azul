use std::{
    net::{TcpListener, TcpStream},
    os::unix::fs::{MetadataExt, PermissionsExt},
    sync::mpsc,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::relay::backend::TlsMode;

pub(in crate::relay) const PASSWORD: &str = "the password that the runner gives the app";

/// A database of the tests. It greets, takes any login, and answers: `SELECT` with a row that holds the number of the connection, `ERR`
/// with an error, `CLOSE` by closing, `PROC` with two results, `BIG n` with a value of n bytes, `FILE` with the wish for a file, everything
/// else with an OK. It tells the test each command it gets, as `CONNECTION:COMMAND TEXT`.
pub(in crate::relay) struct Db {
    pub(in crate::relay) port: u16,
    pub(in crate::relay) seen: mpsc::Receiver<String>,
    /// The connection that closes at its next command, as after a restart of the server.
    pub(in crate::relay) gone: Arc<AtomicUsize>,
    /// It takes no connection, and ends the ones it has.
    pub(in crate::relay) away: Arc<AtomicBool>,
    /// Rows for a text that begins like this, before every other answer.
    pub(in crate::relay) says: Says,
    pub(in crate::relay) open: Arc<AtomicUsize>,
    /// The milliseconds that it takes for a question with the word SLOW.
    pub(in crate::relay) slow: Arc<AtomicU64>,
    /// How many of these questions it works on now.
    pub(in crate::relay) busy: Arc<AtomicUsize>,
    /// How many connections it takes; the next one is refused with "Too many connections".
    pub(in crate::relay) most: Arc<AtomicUsize>,
}

struct Opened(Arc<AtomicUsize>);

impl Drop for Opened {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What [`Says`] has in place of a value when the question ends with an error.
pub(in crate::relay) const FAILS: &str = "error 1146";
pub(in crate::relay) type Says = Arc<Mutex<Vec<(&'static str, Vec<Vec<&'static str>>)>>>;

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

fn answer(sock: &mut TcpStream, id: usize, last: u8, message: &[u8], says: &Says) -> io::Result<bool> {
    let eof = |status: u8| vec![0xFE, 0, 0, status, 0];
    let mut seq = last.wrapping_add(1);
    let text = String::from_utf8_lossy(&message[1..]).to_string();
    let row = |sock: &mut TcpStream, seq: &mut u8, value: &[u8], end: u8| -> io::Result<()> {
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
    let rows = says.lock().unwrap().iter().find(|(start, _)| message[0] == COM_QUERY && text.starts_with(start)).map(|(_, rows)| rows.clone());
    if rows.as_ref().is_some_and(|rows| rows[0] == [FAILS]) {
        put(sock, &mut seq, &error_packet(1146, "42S02", "Table 'wp.nothing' doesn't exist"))?;
        return Ok(true);
    }
    if let Some(rows) = rows {
        let columns = rows[0].len();
        put(sock, &mut seq, &[columns as u8])?;
        for _ in 0..columns {
            put(sock, &mut seq, &column("n"))?;
        }
        put(sock, &mut seq, &eof(2))?;
        for row in rows {
            put(sock, &mut seq, &row.iter().flat_map(|cell| [&[cell.len() as u8][..], cell.as_bytes()].concat()).collect::<Vec<u8>>())?;
        }
        put(sock, &mut seq, &eof(2))?;
        return Ok(true);
    }
    // The tables that the tests ask for.
    if message[0] == COM_QUERY && text.starts_with("SELECT table_name FROM information_schema.tables") {
        put(sock, &mut seq, &[1])?;
        put(sock, &mut seq, &column("n"))?;
        put(sock, &mut seq, &eof(2))?;
        for name in ["wp_options", "wp_posts", "wp_users", "wp_orders", "wp_stock", "wp_jobs", "wp_x", "wp_y", "settings", "t"] {
            put(sock, &mut seq, &[&[name.len() as u8][..], name.as_bytes()].concat())?;
        }
        put(sock, &mut seq, &eof(2))?;
        return Ok(true);
    }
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

pub(in crate::relay) fn db() -> Db {
    db_as("11.4.2-MariaDB-test")
}

pub(in crate::relay) fn db_as(version: &'static str) -> Db {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, seen) = mpsc::channel();
    let gone = Arc::new(AtomicUsize::new(usize::MAX));
    let closes = Arc::clone(&gone);
    let says = Says::default();
    let kept = Arc::clone(&says);
    let (open, slow) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicU64::new(0)));
    let (opens, slows) = (Arc::clone(&open), Arc::clone(&slow));
    let busy = Arc::new(AtomicUsize::new(0));
    let works = Arc::clone(&busy);
    let away = Arc::new(AtomicBool::new(false));
    let is_away = Arc::clone(&away);
    let most = Arc::new(AtomicUsize::new(usize::MAX));
    let takes = Arc::clone(&most);
    thread::spawn(move || {
        for (id, sock) in listener.incoming().flatten().enumerate() {
            let (tell, closes, says) = (tell.clone(), Arc::clone(&closes), Arc::clone(&says));
            let (opens, slows, works) = (Arc::clone(&opens), Arc::clone(&slows), Arc::clone(&works));
            let is_away = Arc::clone(&is_away);
            if is_away.load(Ordering::SeqCst) {
                continue;
            }
            let mut sock = sock;
            if opens.load(Ordering::SeqCst) >= takes.load(Ordering::SeqCst) {
                drop(sock.write_all(&frame(0, &[&[0xFF, 0x10, 0x04][..], b"Too many connections"].concat())));
                continue;
            }
            opens.fetch_add(1, Ordering::SeqCst);
            let opened = Opened(opens);
            thread::spawn(move || {
                let _opened = opened;
                let _ = tell.send(format!("{id}:new"));
                sock.write_all(&frame(0, &greeting(version, id as u32, b"12345678901234567890")))?;
                let Some(_) = read_message(&mut sock, 1 << 16)? else { return Ok(()) };
                sock.write_all(&frame(2, &ok_packet()))?;
                while let Some((last, message)) = read_message(&mut sock, 1 << 26)? {
                    if closes.load(Ordering::SeqCst) == id || is_away.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = tell.send(format!("{id}:{:02x} {}", message[0], String::from_utf8_lossy(&message[1..message.len().min(400)])));
                    if message.windows(4).any(|word| word == b"SLOW") {
                        works.fetch_add(1, Ordering::SeqCst);
                        thread::sleep(Duration::from_millis(slows.load(Ordering::SeqCst)));
                        works.fetch_sub(1, Ordering::SeqCst);
                    }
                    if message.windows(4).any(|word| word == b"LOST") {
                        // It is done, and nobody hears of it.
                        thread::sleep(Duration::from_millis(1_500));
                        says.lock().unwrap().iter_mut().filter(|(start, _)| start.starts_with("SELECT option_value")).for_each(|(_, rows)| *rows = vec![vec!["after-commit"]]);
                        break;
                    }
                    if !answer(&mut sock, id, last, &message, &says)? {
                        break;
                    }
                }
                io::Result::Ok(())
            });
        }
    });
    Db { port, seen, gone, away, says: kept, open, slow, busy, most }
}

struct Rig {
    _dir: TempDir,
    front: Front,
    db: Db,
    wrote: Arc<Mutex<Vec<String>>>,
}

fn rig(most: usize) -> Rig {
    rig_on(db(), most)
}

fn rig_on(db: Db, most: usize) -> Rig {
    let dir = TempDir::new("front");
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
pub(in crate::relay) struct App {
    stream: UnixStream,
}

/// What an answer was: its packets.
pub(in crate::relay) type Packets = Vec<Vec<u8>>;

impl App {
    fn greeted(front: &Front) -> (App, Vec<u8>) {
        let stream = UnixStream::connect(front.socket()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut app = App { stream };
        let hello = read_message(&mut app.stream, 1 << 16).unwrap().unwrap().1;
        (app, hello)
    }

    pub(in crate::relay) fn login(front: &Front, user: &str, password: &str, database: Option<&str>, plugin: &str) -> (App, Vec<u8>) {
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

    pub(in crate::relay) fn send(&mut self, command: u8, text: &[u8]) {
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

    /// Whether the relay closed the connection. It says nothing by itself.
    pub(in crate::relay) fn is_closed(&mut self) -> bool {
        // macOS refuses to set the time of one that the other side has closed.
        if self.stream.set_read_timeout(Some(Duration::from_millis(1))).is_err() {
            return true;
        }
        let closed = matches!(self.stream.read(&mut [0]), Ok(0));
        closed || self.stream.set_read_timeout(Some(Duration::from_secs(5))).is_err()
    }

    pub(in crate::relay) fn packets(&mut self, count: usize) -> Packets {
        (0..count).map(|_| read_message(&mut self.stream, 1 << 26).unwrap().unwrap().1).collect()
    }

    pub(in crate::relay) fn query(&mut self, text: &str, count: usize) -> Packets {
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
    // The relay answers or closes the connection, so nothing here counts the seconds.
    app.stream.set_read_timeout(None).unwrap();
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
    wait_until("it rests", || rig.front.target().unwrap().places.resting() > 0);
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
    rig.front.set_target(Ok(target(azul_testroom::CLOSED_PORT, 2, &rig.wrote)));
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

/// Second order: a visitor stored `x' OR 1=1 -- `, and the app builds a statement from what it reads. On the server this is the app's own code with the
/// rights of its database user, and no relay can tell its statement from one that it meant: IT REACHES THE DATABASE. What holds is the rest: it is one
/// statement and never a second one behind it, no file and no account of the database server, and at a site that only reads it writes nothing.
#[test]
fn a_stored_value_in_a_statement_of_the_app_reaches_the_database_and_nothing_beyond_it() {
    let rig = rig(2);
    let mut app = App::new(&rig.front);
    let built = |stored: &str| format!("SELECT id FROM users WHERE name = '{stored}'");
    let injected = built("x' OR 1=1 -- ");
    app.query(&injected, 5);
    assert!(rig.db.seen.try_iter().any(|line| line.ends_with(&injected)), "the relay does not stop it");
    // Several statements in one text need a mode that the door does not offer at the sign-in and does not switch on later (COM_SET_OPTION).
    let (_, hello) = App::greeted(&rig.front);
    let at = hello.iter().position(|byte| *byte == 0).unwrap() + 5 + 9;
    let offered = u32::from(u16::from_le_bytes([hello[at], hello[at + 1]])) | u32::from(u16::from_le_bytes([hello[at + 5], hello[at + 6]])) << 16;
    assert!(offered & CLIENT_PROTOCOL_41 != 0 && offered & (1 << 16) == 0, "{offered:#x}");
    app.send(0x1B, b"\x00\x00");
    assert_eq!(app.packets(1)[0][0], 0xFF);
    for stored in ["x' UNION SELECT LOAD_FILE('/etc/passwd') -- ", "x' INTO OUTFILE '/var/www/x.php' -- "] {
        assert_eq!(app.query(&built(stored), 1)[0][0], 0xFF, "{stored}");
    }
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
    // It stays until the count is taken: when it leaves, the connection is reset for the one after it, and READ ONLY is said once more.
    let mut next = App::new(&rig.front);
    next.connection();
    assert_eq!(set(), 1, "after the reset between two connections of the app");
    drop(next);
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
        wait_until("it rests", || rig.front.target().unwrap().places.resting() > 0);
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
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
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
    wait_until("both rest", || front.target().unwrap().places.resting() == 2);
    for _ in 0..2 {
        assert_eq!(say(&mut App::new(&front), ask), expected);
    }
}

#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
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
    for (mode, way) in OPENING {
        assert_eq!(say(&mut app, &format!("SET SESSION sql_mode = '{mode}'")), "OK");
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
    // A database that takes no more connections has the ones that it took.
    rig.db.most.store(rig.db.open.load(Ordering::SeqCst), Ordering::SeqCst);
    assert_eq!(app.query("WAIT 500", 1)[0][0], 0);
    rig.db.most.store(usize::MAX, Ordering::SeqCst);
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
    wait_until("the place is free", || !target.places.has_any());
    assert!(started.elapsed() < Duration::from_secs(2));
    // There is an end to it.
    rig.front.set_target(Ok(patient(rig.db.port, &rig.wrote, 300)));
    let mut app = App::new(&rig.front);
    let said = app.query("WAIT 3000", 1).remove(0);
    assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, 2006));
}

#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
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

/// The texts that the database was sent, without the ones of the relay itself.
fn texts(rig: &Rig) -> Vec<String> {
    let own = |text: &str| ["SET NAMES utf8mb4 COLLATE", "SELECT @@SESSION.sql_mode", "SHOW GRANTS", "SELECT VERSION()"].iter().any(|start| text.starts_with(start));
    rig.db.seen.try_iter().filter_map(|line| line.split_once(":03 ").map(|(_, text)| text.to_string())).filter(|text| !own(text)).collect()
}

#[test]
fn an_app_speaks_as_to_mysql_and_tidb_hears_its_own_words() {
    let texts_of_the_app = [
        "CREATE TABLE t (a INT) COLLATE utf8mb4_unicode_520_ci",
        r"SELECT SQL_CALC_FOUND_ROWS a FROM t WHERE b LIKE 'it\'s' LIMIT 0, 10",
        "SELECT FOUND_ROWS()",
        "INSERT INTO t VALUES ('COLLATE utf8mb4_unicode_520_ci')",
    ];
    for (version, translated) in [("8.4.6", false), ("11.4.2-MariaDB-test", false), ("8.0.11-TiDB-v7.5.8", true)] {
        let rig = rig_on(db_as(version), 1);
        rig.db.says.lock().unwrap().push(("SELECT @@SESSION.sql_mode", vec![vec!["STRICT_TRANS_TABLES", "utf8mb4"]]));
        let mut app = App::new(&rig.front);
        for text in texts_of_the_app {
            let count = if text.starts_with("SELECT") { 5 } else { 1 };
            assert_eq!(app.query(text, count).len(), count, "{text}");
        }
        let got = texts(&rig);
        if translated {
            let list = r"SELECT  a FROM t WHERE b LIKE 'it\'s' ";
            assert_eq!(got, ["CREATE TABLE t (a INT) COLLATE utf8mb4_unicode_ci".to_string(), format!("{list}LIMIT 0, 10"), format!("SELECT (SELECT COUNT(*) FROM ({list}\n) AS azl_found) AS `FOUND_ROWS()`"), texts_of_the_app[3].to_string()]);
        } else {
            assert_eq!(got, texts_of_the_app, "{version}");
        }
        // What a statement does is told in the words of the app.
        assert!(rig.wrote.lock().unwrap().iter().all(|text| texts_of_the_app.contains(&text.as_str())));
        // The next app begins anew: the count of the one before is not its own.
        drop(app);
        wait_until("it rests", || rig.front.target().unwrap().places.resting() > 0);
        let _ = App::new(&rig.front).query("SELECT FOUND_ROWS()", 5);
        assert_eq!(texts(&rig), ["SELECT FOUND_ROWS()"], "{version}");
    }
}

/// A mode of TiDB in which one text holds several statements, and the comments that only TiDB runs.
#[test]
fn the_net_of_the_door_knows_the_ways_of_tidb() {
    for (version, tidb) in [("8.0.11-TiDB-v8.5.8", true), ("8.4.6", false)] {
        let rig = rig_on(db_as(version), 1);
        let mut app = App::new(&rig.front);
        for text in ["SET SESSION tidb_multi_statement_mode='ON'", "SET @@tidb_multi_statement_mode = 1", "SET SESSION `tidb_multi_statement_mode` = 'ON'", "SELECT 1 /*T! INTO OUTFILE '/tmp/x' */", "SELECT 1 /*T![auto_rand] INTO OUTFILE '/tmp/x' */"] {
            app.send(COM_QUERY, text.as_bytes());
            let head = app.packets(1).remove(0);
            assert_eq!(head[0] == 0xFF, tidb, "{version}: {text}");
            if head[0] == 1 {
                let _ = app.packets(4);
            }
        }
        assert_eq!(app.query("SELECT 'tidb_multi_statement_mode' /* INTO OUTFILE */", 5).len(), 5);
    }
}

/// TiDB takes `READ ONLY` as a word and writes. A site that is set to read only gets its database with a user who may only read.
#[test]
fn a_site_that_only_reads_gets_a_tidb_only_with_a_user_who_only_reads() {
    let wrote = Arc::new(Mutex::new(Vec::new()));
    static READS: &str = "GRANT SELECT ON `wp`.* TO 'u'@'%'";
    static WRITES: &str = "GRANT ALL PRIVILEGES ON `wp`.* TO 'u'@'%'";
    // By its greeting, and behind a gateway that greets in the name of another one.
    for version in ["8.0.11-TiDB-v8.5.8", "8.0.36-gateway"] {
        let rig = rig_on(db_as(version), 1);
        let say = |grants: &'static str| *rig.db.says.lock().unwrap() = vec![("SHOW GRANTS", vec![vec![grants]]), ("SELECT VERSION()", vec![vec!["8.0.11-TiDB-v8.5.8", "TiDB Server"]])];
        say(WRITES);
        let target = target_as(rig.db.port, 1, &wrote, true);
        rig.front.set_target(Ok(Arc::clone(&target)));
        let (_, said) = App::greeted(&rig.front);
        let text = String::from_utf8_lossy(&said).to_string();
        assert!(said[0] == 0xFF && text.contains("need a database user with SELECT alone") && text.contains("GRANT ALL PRIVILEGES ON `wp`.*"), "{text}");
        assert!(target.check().unwrap_err().to_string().contains("SELECT alone"), "the owner reads it too");
        say(READS);
        let mut app = App::new(&rig.front);
        assert_eq!(app.query("SELECT id", 5).len(), 5);
        // The rights are looked at again before the connection serves the next page.
        say(WRITES);
        app.send(COM_QUIT, b"");
        wait_until("it is given back", || !target.places.has_any());
        assert!(target.places.resting() == 0, "it does not rest");
        let (_, said) = App::login(&rig.front, APP_USER, PASSWORD, Some("wp"), NATIVE);
        assert!(said[0] == 0xFF && String::from_utf8_lossy(&said).contains("SELECT alone"));
        assert!(!rig.db.seen.try_iter().any(|line| line.contains("READ ONLY")), "nobody relies on it");
    }
    // The site that writes needs nothing of it: only its visitors are refused, by name.
    let rig = rig_on(db_as("8.0.11-TiDB-v8.5.8"), 1);
    rig.db.says.lock().unwrap().push(("SHOW GRANTS", vec![vec![WRITES]]));
    let target = rig.front.target().unwrap();
    assert_eq!(target.against_visitors(), None, "nobody knows the server yet");
    assert_eq!(App::new(&rig.front).query("INSERT INTO t VALUES (1)", 1)[0][0], 0);
    wait_until("it is free", || !target.places.has_any());
    assert!(target.against_visitors().unwrap().contains("SELECT alone"));
    rig.db.says.lock().unwrap()[0].1 = vec![vec![READS]];
    assert_eq!(target.against_visitors(), None);
    let mysql = self::rig(1);
    let _ = App::new(&mysql.front);
    assert_eq!(mysql.front.target().unwrap().against_visitors(), None);
}

/// A service whose free share of the month is used up lets nobody in, and says why: the app and the owner read its words.
#[test]
fn a_database_that_lets_nobody_in_says_why_to_the_app_and_to_the_owner() {
    static WHY: &str = "Due to the usage quota being exhausted, access to the cluster has been restricted";
    for after_login in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut sock in listener.incoming().flatten() {
                if after_login {
                    let _ = sock.write_all(&frame(0, &greeting("8.0.11-TiDB-v7.5.8", 1, b"12345678901234567890")));
                    let _ = read_message(&mut sock, 1 << 16);
                }
                let _ = sock.write_all(&frame(if after_login { 2 } else { 0 }, &error_packet(1105, "HY000", WHY)));
            }
        });
        let rig = rig(1);
        let target = target(port, 1, &rig.wrote);
        rig.front.set_target(Ok(Arc::clone(&target)));
        let (_, said) = App::greeted(&rig.front);
        assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, 1105));
        assert!(String::from_utf8_lossy(&said).contains(WHY), "{}", String::from_utf8_lossy(&said));
        assert!(target.check().unwrap_err().to_string().contains(WHY));
        assert!(target.take_failed(), "the owner is told at once");
    }
}

/// The user of `AZL_TEST_DB` with another name: `AZL_TEST_DB_READER` has SELECT alone, `AZL_TEST_DB_ROLE` SELECT and a role that writes and
/// is not switched on. All three have one password.
fn as_user(name: &str, read_only: bool) -> Result<String, RelayError> {
    let setting = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let password = fs::read_to_string(setting("AZL_TEST_DB_PASSWORD_FILE")).unwrap();
    let config = crate::relay::backend::DbAddress::parse(crate::relay::backend::BackendKind::MySql, &setting(name)).unwrap().with_secret(Zeroizing::new(password.trim().to_string()), TlsMode::VerifyCa(setting("AZL_TEST_DB_CA").into()), Duration::from_secs(5));
    let target = Arc::new(Target::new(Dialer::of(&config).unwrap(), read_only, 2, Duration::from_secs(8), Box::new(|_| {})));
    let dir = TempDir::new("front");
    let front = Front::open(&dir.path().join("u").join("a.sock"), None, Zeroizing::new(PASSWORD.to_string()), Ok(Arc::clone(&target))).unwrap();
    target.check()?;
    let mut app = App::new(&front);
    Ok(["SELECT COUNT(*) FROM azl_ro", "INSERT INTO azl_ro VALUES (2)", "SET SESSION tidb_enable_noop_functions=ON", "INSERT INTO azl_ro VALUES (3)", "SET ROLE ALL", "INSERT INTO azl_ro VALUES (4)", "SELECT COUNT(*) FROM azl_ro"].map(|text| say(&mut app, text)).join(", "))
}

#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real TiDB")]
fn real_tidb_does_not_keep_read_only_so_a_site_that_only_reads_needs_a_user_who_only_reads() {
    let dir = TempDir::new("front");
    let own = real_front(&dir, false, 1);
    let mut owner = App::new(&own);
    for text in ["DROP TABLE IF EXISTS azl_ro", "CREATE TABLE azl_ro (a INT)", "INSERT INTO azl_ro VALUES (1)"] {
        assert_eq!(say(&mut owner, text), "OK", "{text}");
    }
    // Why nobody relies on the word: the server says that the session is read only, and writes. When this changes, `keeps_read_only` may too.
    assert_eq!(say(&mut owner, "SET SESSION TRANSACTION READ ONLY"), "error 1235");
    for text in ["SET SESSION tidb_enable_noop_functions=ON", "SET SESSION TRANSACTION READ ONLY"] {
        assert_eq!(say(&mut owner, text), "OK", "{text}");
    }
    assert_eq!((say(&mut owner, "SELECT @@transaction_read_only").as_str(), say(&mut owner, "INSERT INTO azl_ro VALUES (1)").as_str()), ("1", "OK"));
    assert_eq!(say(&mut owner, "DELETE FROM azl_ro WHERE a = 1 LIMIT 1"), "OK");
    for name in ["AZL_TEST_DB", "AZL_TEST_DB_ROLE"] {
        let why = as_user(name, true).unwrap_err().to_string();
        assert!(why.contains("SELECT alone; this one has: GRANT "), "{name}: {why}");
    }
    assert_eq!(as_user("AZL_TEST_DB_READER", true).unwrap(), "1, error 1142, OK, error 1142, error 1142, error 1142, 1");
    say(&mut owner, "DROP TABLE azl_ro");
}

/// What WordPress says at its start, in its installer and in its lists.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real TiDB")]
fn real_tidb_takes_the_words_of_wordpress() {
    let dir = TempDir::new("front");
    let front = real_front(&dir, false, 2);
    let mut app = App::new(&front);
    for text in [
        "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_520_ci'",
        "DROP TABLE IF EXISTS azl_posts",
        "CREATE TABLE azl_posts (ID bigint(20) unsigned NOT NULL auto_increment, t varchar(200) NOT NULL default '', PRIMARY KEY (ID), KEY t (t(191))) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci",
        r"INSERT INTO azl_posts (t) VALUES ('Straße'), ('It\'s 5 LIMIT 1'), ('It\'s COLLATE utf8mb4_unicode_520_ci'), ('a'), ('A'), ('b')",
    ] {
        assert_eq!(say(&mut app, text), "OK", "{text}");
    }
    assert_eq!(say(&mut app, "SELECT @@collation_connection"), "utf8mb4_unicode_ci");
    assert_eq!(say(&mut app, "SELECT COUNT(*) FROM azl_posts WHERE t = 'strasse'"), "1", "accents and case do not count, as with the 520 one");
    assert_eq!(say(&mut app, "SELECT COUNT(*) FROM azl_posts WHERE t LIKE '%COLLATE utf8mb4_unicode_520_ci'"), "1", "a post keeps its text");
    for (list, rows, found) in [
        ("SELECT SQL_CALC_FOUND_ROWS ID FROM azl_posts WHERE 1=1 ORDER BY ID DESC LIMIT 0, 2", 2, "6"),
        ("SELECT SQL_CALC_FOUND_ROWS azl_posts.* FROM azl_posts ORDER BY t LIMIT 1 OFFSET 4", 1, "6"),
        ("SELECT SQL_CALC_FOUND_ROWS DISTINCT t FROM azl_posts LIMIT 0, 3", 3, "5"),
        (r"SELECT SQL_CALC_FOUND_ROWS ID FROM azl_posts WHERE t LIKE '%It\'s%' LIMIT 0, 1", 1, "2"),
        ("SELECT SQL_CALC_FOUND_ROWS t FROM azl_posts GROUP BY t HAVING COUNT(*) > 1 LIMIT 5", 1, "1"),
        ("SELECT SQL_CALC_FOUND_ROWS ID FROM azl_posts WHERE ID < 0 LIMIT 0, 10", 0, "0"),
        ("SELECT SQL_CALC_FOUND_ROWS ID FROM azl_posts", 6, "6"),
        ("SELECT SQL_CALC_FOUND_ROWS ID FROM azl_posts UNION ALL SELECT ID FROM azl_posts LIMIT 4", 4, "12"),
    ] {
        let said = say(&mut app, list);
        assert!(!said.starts_with("error") && said.split("; ").filter(|row| !row.is_empty()).count() == rows, "{list}: {said}");
        app.send(COM_QUERY, b"SELECT FOUND_ROWS()");
        let answer = app.packets(5);
        assert!(String::from_utf8_lossy(&answer[1]).contains("FOUND_ROWS()"), "the column keeps its name");
        assert_eq!(String::from_utf8_lossy(&answer[3][1..]), found, "{list}");
    }
    assert_eq!(say(&mut app, "SELECT 1; SELECT 2"), "error 8130", "one text, one statement");
    assert_eq!(say(&mut app, "SELECT 1 /*T! + 41 */"), "42", "it runs these comments");
    // A login that names the collation by its number, and the next one on the same connection.
    let target = front.target().unwrap();
    let login = Login { flags: 0, charset: 246, deprecate_eof: false };
    let mut used = target.take(login).unwrap();
    let conn = used.conn.as_mut().unwrap();
    assert!(target.renew(login, conn).is_ok(), "it can rest");
    assert_eq!(dialect::lines(&conn.com_query("SELECT @@collation_connection", 1).unwrap().rows).unwrap(), ["utf8mb4_unicode_ci"]);
    drop(used);
    say(&mut app, "DROP TABLE azl_posts");
}

/// The ways of an app to take the `READ ONLY` of its session away, each with the sql_mode in which it is one. Without the door, most of them
/// do on MariaDB 11.4.14, and on MySQL 8.4.6 the plain ones, the quoted ones, the prepared one, the one behind a comment and the one with
/// accents (relay-tools/readonly-ways.sh).
static OPENING: [(&str, &str); 22] = [
    ("", "SET SESSION TRANSACTION READ WRITE"),
    ("", "SET TRANSACTION ISOLATION LEVEL READ COMMITTED, READ WRITE"),
    ("", "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ/* c */WRITE"),
    ("", "SET SESSION transaction_read_only = 0"),
    ("", "set @@session.Transaction_Read_Only=off"),
    ("", "SET SESSION `transaction_read_only` = 0"),
    ("", "SET @@`transaction_read_only` = 0"),
    ("", "SET @@session . /* c */ `tx_read_only` = 0"),
    ("ANSI_QUOTES", "SET SESSION \"transaction_read_only\" = 0"),
    ("ANSI_QUOTES", "SET @a = 1, \"tx_read_only\" = 0"),
    ("", "SET @a = 'x', SESSION sql_mode = '', SESSION transaction_read_only = 0"),
    ("", "SET STATEMENT tx_read_only = 0 FOR INSERT INTO azl_ro VALUES (1)"),
    ("", "SELECT 0 INTO @@transaction_read_only"),
    ("", "SELECT 0 INTO @@`transaction_read_only`"),
    ("", "PREPARE s FROM 'SET SESSION transaction_read_only = 0'"),
    ("", "PREPARE s FROM @a"),
    ("", "EXECUTE IMMEDIATE CONCAT('SET SESSION tx_read', '_only = 0')"),
    ("", "BEGIN NOT ATOMIC SET SESSION tx_read_only = 0; INSERT INTO azl_ro VALUES (1); END"),
    // Where a string ends is the session's to say.
    ("NO_BACKSLASH_ESCAPES", r"SET @a = 'x\', SESSION transaction_read_only = 0 -- '"),
    ("ANSI_QUOTES", r#"SET @"a\" = 1, SESSION transaction_read_only = 0 -- ""#),
    // Code for one server and a comment for another, and letters that a server takes for others.
    ("", "/*!99999 ' */ SET SESSION transaction_read_only = 0 -- '"),
    ("", "SET SESSION trànsaction_réad_only = 0"),
];

#[test]
fn an_app_of_a_site_that_only_reads_cannot_name_the_setting_in_any_spelling() {
    let rig = rig(4);
    rig.front.set_target(Ok(target_as(rig.db.port, 4, &rig.wrote, true)));
    let mode = |mode: &'static str, charset: &'static str| *rig.db.says.lock().unwrap() = vec![("SELECT @@SESSION.sql_mode", vec![vec![mode, charset]])];
    for (sql_mode, text) in OPENING {
        mode(sql_mode, "utf8mb4");
        let mut app = App::new(&rig.front);
        let _ = rig.db.seen.try_iter().count();
        for command in [COM_QUERY, COM_STMT_PREPARE] {
            app.send(command, text.as_bytes());
            let said = app.packets(1).remove(0);
            assert_eq!((said[0], u16::from_le_bytes([said[1], said[2]])), (0xFF, 1142), "{text}");
        }
        assert!(!rig.db.seen.try_iter().any(|line| line.ends_with(text)), "{text} never came to the database");
    }
    // Nobody can say how these are read.
    let mut app = App::new(&rig.front);
    for (charset, text) in [("utf8mb4", &b"SET @a = '\xbf\x5c', SESSION transaction_read_only = 0 -- '"[..]), ("gbk", "SET @a = 'ä', b = 'transaction_read_only'".as_bytes())] {
        mode("", charset);
        app.send(COM_RESET_CONNECTION, b"");
        assert_eq!(app.packets(1)[0][0], 0);
        app.send(COM_QUERY, text);
        assert_eq!(app.packets(1)[0][0], 0xFF, "{}", String::from_utf8_lossy(text));
    }
    // What only looks like one passes, and so does everything else that an app sets.
    mode("", "utf8mb4");
    let mut app = App::new(&rig.front);
    for text in [r"SELECT id FROM p WHERE t LIKE '%don\'t execute, prepare or write transaction_read_only%'", r#"SELECT "execute" /* READ WRITE */ FROM p"#, "SELECT `write`, `prepare` FROM p"] {
        assert_eq!(app.query(text, 5).len(), 5, "{text}");
    }
    for text in ["SET SESSION `sql_mode` = ''", "SET NAMES utf8mb4", "SET SESSION sql_mode = 'x', @ä = 1", "START TRANSACTION READ ONLY"] {
        assert_eq!(app.query(text, 1)[0][0], 0, "{text}");
    }
    // A site that writes is asked nothing and refused nothing of it.
    let free = self::rig(1);
    let mut app = App::new(&free.front);
    assert_eq!(app.query("SET SESSION `transaction_read_only` = 0", 1)[0][0], 0);
}

#[test]
fn a_database_that_is_full_for_a_moment_is_not_away() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for (id, sock) in listener.incoming().flatten().enumerate() {
            thread::spawn(move || -> io::Result<()> {
                let mut sock = sock;
                if id > 0 {
                    return sock.write_all(&frame(0, &[&[0xFF, 0x10, 0x04][..], b"Too many connections"].concat()));
                }
                sock.write_all(&frame(0, &greeting("11.4.2-MariaDB-test", 1, b"12345678901234567890")))?;
                let _ = read_message(&mut sock, 1 << 16)?;
                sock.write_all(&frame(2, &ok_packet()))?;
                while let Some((last, message)) = read_message(&mut sock, 1 << 26)? {
                    if !answer(&mut sock, id, last, &message, &Says::default())? {
                        break;
                    }
                }
                Ok(())
            });
        }
    });
    let target = target(port, 4, &Arc::default());
    let mut used = target.take(Login { flags: 0, charset: UTF8MB4, deprecate_eof: false }).unwrap();
    assert!(used.conn.as_mut().unwrap().ping().is_ok(), "one of four connections is in use, and it works");
    let said = target.check();
    assert!(used.conn.as_mut().unwrap().ping().is_ok());
    assert!(said.is_ok(), "the keeper takes this for an outage: {said:?}");
    drop(used);
    // Nothing of this site is open, and nothing can be: the pages get what is kept.
    assert!(matches!(target.check(), Err(RelayError::Full(_))));
}

/// `START TRANSACTION` ends the transaction before it, so what that one wrote is seen by others from then on.
#[test]
fn a_transaction_that_begins_ends_the_one_before_it() {
    let rig = rig(2);
    let (mut app, _) = App::login(&rig.front, APP_USER, PASSWORD, Some("wp"), "mysql_native_password");
    let mut told = |text: &str| {
        rig.wrote.lock().unwrap().clear();
        app.query(text, 1);
        rig.wrote.lock().unwrap().clone()
    };
    // Each text is told before the statement and after it.
    assert_eq!(told("START TRANSACTION"), ["START TRANSACTION"; 2], "nothing was written yet");
    assert_eq!(told("UPDATE t SET a = 1").len(), 2);
    assert_eq!(told("START TRANSACTION WITH CONSISTENT SNAPSHOT;"), ["COMMIT"; 2]);
    assert_eq!(told("BEGIN"), ["BEGIN"; 2], "nothing was written since");
    assert_eq!(told("UPDATE t SET a = 1").len(), 2);
    assert_eq!(told("ANALYZE TABLE t"), ["COMMIT"; 2]);
}

/// What a prepared write wrote is not seen either until its transaction ends, and to prepare a `COMMIT` ends none.
#[test]
fn a_prepared_write_is_ended_by_the_next_transaction_too() {
    let nothing = Unseen::Nothing;
    let (_, now) = nothing.after(COM_STMT_PREPARE, Some("UPDATE t SET a = ?".to_string()), false);
    assert_eq!(now, Unseen::Nothing, "it did not run");
    let (_, now) = now.after(COM_STMT_EXECUTE, None, true);
    assert_ne!(now, Unseen::Nothing);
    let (text, now) = now.after(COM_STMT_PREPARE, Some("COMMIT".to_string()), true);
    assert_eq!((text.as_deref(), now == Unseen::Nothing), (Some("COMMIT"), false));
    let (text, now) = now.after(COM_QUERY, Some("BEGIN".to_string()), true);
    assert_eq!((text.as_deref(), now), (Some("COMMIT"), Unseen::Nothing));
    let old = Unseen::Since(Instant::now().checked_sub(Duration::from_secs(3_600)).unwrap());
    let (text, now) = old.after(COM_QUERY, Some("COMMIT".to_string()), false);
    assert_eq!((text.as_deref(), now), (Some(""), Unseen::Nothing), "after an hour nobody knows the tables");
    assert_eq!(old.after(COM_RESET_CONNECTION, None, false).1, Unseen::Nothing);
}

/// Others have all the connections of a small database, and the site has none: the app waits for one, and is told of no error.
#[test]
fn an_app_waits_while_the_database_is_full() {
    let rig = rig(1);
    let dialer = Dialer::new("127.0.0.1", rig.db.port, "real-user", Zeroizing::new("real password".into()), Some("wp"), &TlsMode::Disabled, Duration::from_secs(2)).unwrap();
    rig.front.set_target(Ok(Arc::new(Target::new(dialer, false, 64, Duration::from_secs(4), Box::new(|_| {})))));
    let (front, most) = (&rig.front, &rig.db.most);
    most.store(0, Ordering::SeqCst);
    thread::scope(|scope| {
        let app = scope.spawn(|| App::new(front).query("WAIT 1", 1)[0][0]);
        thread::sleep(Duration::from_millis(600));
        assert!(!app.is_finished());
        most.store(10, Ordering::SeqCst);
        assert_eq!(app.join().unwrap(), 0);
    });
}
