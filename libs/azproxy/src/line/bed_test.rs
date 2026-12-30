//! The test bed of the line: a real listener, a site with what a test needs, and a page that speaks the frames by hand (it does not use the
//! code under test to write or read them).

use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use super::{
    plan::{Mail, MailTo, Plan, Target, Who},
    reach::Reach,
    Functions, Line, Mailer, Most, Outside,
};
use crate::{
    address::is_public,
    clock::Clock,
    edge::Rate,
    limits::Limits,
    proxy_protocol::Trusted,
    relay::{
        backend::{BackendKind, BindValue, Column, QueryResult, RelayError, SqlBackend, Transaction},
        service::SiteRelay,
        store::{BrowserAccess, RelayConfig, WritePolicy},
        Relay, VisitorClaims,
    },
    server::{Mode, Server, Shared, Stop},
    site::Site,
    sites::Sites,
    sqlgate::{
        allowlist::{Allowlist, Entry, Kind, Rule},
        normalize::{normalize, Dialect, Limits as TextLimits, Value as Claim},
    },
};

pub const HOST: &str = "blog.example.org";

type Answer = Box<dyn Fn(&str, &[BindValue]) -> Result<QueryResult, RelayError> + Send + Sync>;

/// A database that writes down what it is asked.
pub struct Fake {
    pub asked: Arc<Mutex<Vec<(String, Vec<BindValue>)>>>,
    pub answer: Arc<Answer>,
}

impl Fake {
    fn run(&self, prefix: &str, sql: &str, args: &[BindValue]) -> Result<QueryResult, RelayError> {
        self.asked.lock().unwrap().push((format!("{prefix}{sql}"), args.to_vec()));
        (self.answer)(sql, args)
    }
}

impl SqlBackend for Fake {
    fn kind(&self) -> BackendKind {
        BackendKind::MySql
    }
    fn check(&self) -> Result<(), RelayError> {
        Ok(())
    }
    fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
        Ok(())
    }
    fn execute(&self, sql: &str, args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
        self.run("", sql, args)
    }
    fn begin(&self) -> Result<Box<dyn Transaction>, RelayError> {
        self.asked.lock().unwrap().push(("BEGIN".into(), vec![]));
        Ok(Box::new(FakeTransaction { db: Fake { asked: Arc::clone(&self.asked), answer: Arc::clone(&self.answer) }, ended: false }))
    }
}

struct FakeTransaction {
    db: Fake,
    ended: bool,
}

impl Transaction for FakeTransaction {
    fn execute_in(&mut self, _kind: Kind, sql: &str, args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
        self.db.run("tx: ", sql, args)
    }
    fn end(mut self: Box<Self>, save: bool) -> Result<(), RelayError> {
        self.ended = true;
        self.db.asked.lock().unwrap().push((if save { "COMMIT" } else { "ROLLBACK" }.into(), vec![]));
        Ok(())
    }
}

impl Drop for FakeTransaction {
    fn drop(&mut self) {
        if !self.ended {
            self.db.asked.lock().unwrap().push(("CLOSED".into(), vec![]));
        }
    }
}

pub fn rows(columns: &[&str], rows: Vec<Vec<BindValue>>) -> QueryResult {
    QueryResult { columns: columns.iter().map(|name| Column { name: (*name).into(), org_name: (*name).into(), sql_type: "VARCHAR".into() }).collect(), rows, affected: 0, last_insert_id: None, truncated: false, found: None }
}

/// The statements of the site: a read, a write of the visitor's own rows, and one with a value in its text.
pub static STATEMENTS: [&str; 4] = ["SELECT id FROM t WHERE a = ?", "UPDATE t SET a = ? WHERE owner = ?", "SELECT id FROM t WHERE kind = 'post' AND a = ? LIMIT 10", "SELECT big FROM t WHERE a = ?"];

pub fn entries() -> Vec<Entry> {
    let mut out: Vec<Entry> = STATEMENTS.iter().enumerate().map(|(at, sql)| Entry::from_source(&normalize(sql, Dialect::default(), TextLimits::default()).unwrap(), &format!("s{at}"), "main", "test", &[1; 32]).unwrap()).collect();
    out[1].rules[1] = Rule::Set("user.id".into());
    out
}

pub fn handle(at: usize) -> String {
    entries()[at].handle.clone()
}

/// What a test changes about the site.
pub struct Bed {
    pub config: RelayConfig,
    pub answer: Answer,
    pub most: Most,
    pub plan: Plan,
    pub functions: Option<Functions>,
    /// Which addresses may be reached.
    pub allowed: fn(std::net::IpAddr) -> bool,
    pub database: bool,
    /// The connections come through a balancer that names the address of the visitor, so that a test can have many visitors.
    pub balancer: bool,
}

impl Default for Bed {
    fn default() -> Bed {
        Bed {
            config: RelayConfig { site: HOST.into(), engine: BackendKind::MySql, browser: BrowserAccess::Write, who_may_write: WritePolicy::Authenticated, stmts_per_10s: 100_000, cache_enabled: false, ..RelayConfig::default() },
            answer: Box::new(|_, args| Ok(rows(&["id"], vec![vec![args.first().cloned().unwrap_or(BindValue::Null)]]))),
            most: Most::default(),
            plan: Plan::default(),
            functions: None,
            allowed: is_public,
            database: true,
            balancer: false,
        }
    }
}

/// A listener with one site.
pub struct Running {
    pub addr: SocketAddr,
    pub sites: Arc<Sites>,
    pub shared: Arc<Shared>,
    pub asked: Arc<Mutex<Vec<(String, Vec<BindValue>)>>>,
    /// The tokens that are good: who has it.
    pub tokens: Arc<Mutex<HashMap<String, VisitorClaims>>>,
    /// The mails that went out: the receiver and the text.
    pub mails: Arc<Mutex<Vec<(String, String)>>>,
    pub mail_works: Arc<AtomicBool>,
    balancer: bool,
    stop: Stop,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A visitor who has signed in. The token of the relay changes with the time, the session stays.
pub fn person(session: &str, id: i64) -> VisitorClaims {
    let mut claims = VisitorClaims { token: format!("{session}.1").into_bytes(), signed_in: true, ..VisitorClaims::default() };
    claims.claims.insert("user.id".into(), Claim::Int(id));
    claims.claims.insert("user.email".into(), Claim::Bytes(format!("{session}@mail.example").into_bytes()));
    claims
}

/// A far side on this computer. The name leads to `::1` as well, which a datagram would go to, so UDP gets the address.
pub fn target(name: &str, port: u16, who: Who) -> Target {
    Target { name: name.into(), host: if name == "far" || name == "mine" || name == "shut" { "localhost" } else { "127.0.0.1" }.into(), port, who: vec![who] }
}

pub fn mail_rules(per_visitor: u64, per_site: u64) -> Mail {
    Mail { to: vec![MailTo::Visitor, MailTo::Address("office@blog.example".into())], per_visitor: Rate::new(per_visitor, 3_600), per_site: Rate::new(per_site, 86_400) }
}

impl Bed {
    pub fn start(self) -> Running {
        self.start_with(None, |sites, clock| Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap())
    }

    pub fn start_live(self, live: Site) -> Running {
        self.start_with(Some(live), |sites, clock| Server::bind("127.0.0.1", 0, sites, Limits::default(), clock).unwrap())
    }

    pub fn start_mode(self, mode: Mode) -> Running {
        self.start_with(None, |sites, clock| Server::bind_mode("127.0.0.1", 0, mode, sites, Limits::default(), clock).unwrap())
    }

    fn start_with(self, live: Option<Site>, bind: impl FnOnce(Arc<Sites>, Clock) -> Server) -> Running {
        let (asked, tokens, mails, mail_works) = (Arc::default(), Arc::<Mutex<HashMap<String, VisitorClaims>>>::default(), Arc::<Mutex<Vec<(String, String)>>>::default(), Arc::new(AtomicBool::new(true)));
        let shared = Arc::new(Shared::new(live));
        if self.database {
            let mut list = Allowlist::new(self.config.browser_text, 100);
            entries().into_iter().for_each(|entry| list.insert(entry).unwrap());
            let relay = Relay::new(self.config, list, Arc::new(Fake { asked: Arc::clone(&asked), answer: Arc::new(self.answer) }), None);
            shared.set_relay(Some(Arc::new(SiteRelay::for_visitors(Arc::new(relay)))));
        }
        let (plan, functions, has_mail) = (self.plan, self.functions, Arc::clone(&mails));
        let outside = Outside {
            reach: Reach { allowed: self.allowed, not_here: false, ..Reach::default() },
            claims: {
                let tokens = Arc::clone(&tokens);
                Arc::new(move |_, token, _, _| match token {
                    None => Ok(VisitorClaims::anonymous()),
                    Some(token) => tokens.lock().unwrap().get(token).cloned().ok_or(()),
                })
            },
            plan: Arc::new(move |_| plan.clone()),
            functions: Arc::new(move |_| functions.clone()),
            mailer: {
                let works = Arc::clone(&mail_works);
                Arc::new(move |_| {
                    let (mails, works) = (Arc::clone(&has_mail), Arc::clone(&works));
                    Some(Mailer {
                        from: "blog@blog.example".into(),
                        send: Arc::new(move |to, text| {
                            if !works.load(Ordering::SeqCst) {
                                return Err("the server said 550 secret".into());
                            }
                            mails.lock().unwrap().push((to.into(), text.into()));
                            Ok(())
                        }),
                    })
                })
            },
        };
        let sites = Arc::new(Sites::new().with_line(Arc::new(Line::new(self.most, outside))));
        sites.add(HOST, Arc::clone(&shared));
        sites.line().switch(HOST, true);
        let clock: Clock = Arc::new(|| 1_800_000_000);
        let trusted = if self.balancer { Trusted::parse("127.0.0.1").unwrap() } else { Trusted::default() };
        let server = bind(Arc::clone(&sites), clock).with_trusted(trusted);
        let (addr, stop) = (server.addr(), server.stop_handle());
        let thread = Some(thread::spawn(move || server.run()));
        Running { addr, sites, shared, asked, tokens, mails, mail_works, balancer: self.balancer, stop, thread }
    }
}

/// The head of an upgrade as a browser sends it.
pub fn upgrade(origin: &str, protocols: &str) -> String {
    format!("GET /_azl/line HTTP/1.1\r\nHost: {HOST}\r\nConnection: Upgrade\r\nPragma: no-cache\r\nUpgrade: websocket\r\nOrigin: {origin}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: {protocols}\r\n\r\n")
}

pub fn read_head(stream: &mut impl Read) -> String {
    let mut out = Vec::new();
    let mut byte = [0u8; 1];
    while !out.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            break;
        }
        out.push(byte[0]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A frame of the line that the server sent, or how the socket ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Got {
    Frame { kind: u8, id: u32, body: Vec<u8> },
    Ping,
    Pong(Vec<u8>),
    Closed(u16, String),
    /// The connection ended without a close frame.
    Gone,
}

/// A page with an open line.
pub struct Page<S: Read + Write = TcpStream> {
    pub stream: S,
    pub hello: Value,
    /// Whether what is read is given back as credit.
    pub gives_credit: bool,
    /// The bytes that may be sent on each stream, and what came while credit was waited for.
    credit: HashMap<u32, usize>,
    owed: HashMap<u32, usize>,
    later: VecDeque<Got>,
}

pub const OPEN: u8 = 1;
pub const OPENED: u8 = 2;
pub const DATA: u8 = 3;
pub const WINDOW: u8 = 4;
pub const END: u8 = 5;
pub const CLOSE: u8 = 6;
pub const TOKEN: u8 = 7;
pub const HELLO: u8 = 8;
pub const LEAVE: u8 = 9;

impl Page<TcpStream> {
    pub fn new(running: &Running, token: Option<&str>) -> Page {
        Page::on(running.connect(), "http", token)
    }
}

impl Running {
    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.set_nodelay(true).unwrap();
        stream
    }

    /// A connection of the visitor at `address`, on a bed with a balancer.
    pub fn connect_from(&self, address: [u8; 4]) -> TcpStream {
        assert!(self.balancer);
        let mut stream = self.connect();
        // A PROXY protocol header, version 2: signature, PROXY, TCP over IPv4, 12 bytes: from, to, ports.
        let head = [&b"\r\n\r\n\0\r\nQUIT\n"[..], &[0x21, 0x11, 0, 12], &address, &[127, 0, 0, 1, 0x30, 0x39, 0, 80]].concat();
        stream.write_all(&head).unwrap();
        stream
    }

    /// What the server says to an upgrade that is not to be: the head, and the close code when there is one.
    pub fn refused(&self, head: &str) -> (String, Option<u16>) {
        let mut stream = self.connect();
        stream.write_all(head.as_bytes()).unwrap();
        let answer = read_head(&mut stream);
        let status = answer.split(' ').nth(1).unwrap_or("").to_string();
        if status != "101" {
            return (status, None);
        }
        let mut page = Page { stream, hello: Value::Null, gives_credit: false, credit: HashMap::new(), owed: HashMap::new(), later: VecDeque::new() };
        match page.next() {
            Got::Closed(code, _) => (status, Some(code)),
            other => panic!("{other:?}"),
        }
    }

    pub fn sign_in(&self, token: &str, who: VisitorClaims) {
        self.tokens.lock().unwrap().insert(token.into(), who);
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().iter().map(|(sql, _)| sql.clone()).collect()
    }
}

impl<S: Read + Write> Page<S> {
    pub fn on(mut stream: S, scheme: &str, token: Option<&str>) -> Page<S> {
        let protocols = token.map_or("azl.v1".to_string(), |token| format!("azl.v1, azl.token.{token}"));
        stream.write_all(upgrade(&format!("{scheme}://{HOST}"), &protocols).as_bytes()).unwrap();
        stream.flush().unwrap();
        let head = read_head(&mut stream);
        assert!(head.starts_with("HTTP/1.1 101 ") && head.contains("\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n") && head.contains("\r\nSec-WebSocket-Protocol: azl.v1\r\n"), "{head}");
        assert!(token.is_none_or(|token| !head.contains(token)), "the token is not said again");
        let mut page = Page { stream, hello: Value::Null, gives_credit: true, credit: HashMap::new(), owed: HashMap::new(), later: VecDeque::new() };
        match page.next() {
            Got::Frame { kind: HELLO, id: 0, body } => page.hello = serde_json::from_slice(&body).unwrap(),
            other => panic!("{other:?}"),
        }
        page
    }

    pub fn raw(&mut self, first: u8, payload: &[u8]) {
        let mut out = vec![first];
        match payload.len() {
            len @ 0..=125 => out.push(0x80 | len as u8),
            len @ 126..=65_535 => out.extend_from_slice(&[0x80 | 126, (len >> 8) as u8, len as u8]),
            len => {
                out.push(0x80 | 127);
                out.extend_from_slice(&(len as u64).to_be_bytes());
            }
        }
        let mask = [0x11, 0x22, 0x33, 0x44];
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(at, byte)| byte ^ mask[at % 4]));
        self.stream.write_all(&out).unwrap();
        self.stream.flush().unwrap();
    }

    /// Sends bytes as a program does that has more of them than credit.
    pub fn send_all(&mut self, id: u32, bytes: &[u8]) {
        let mut at = 0;
        while at < bytes.len() {
            let credit = *self.credit.entry(id).or_insert(65_536);
            if credit == 0 {
                // It may have been closed while an earlier call waited: then no credit comes any more.
                if self.later.iter().any(|got| matches!(got, Got::Frame { kind: CLOSE, id: of, .. } if *of == id)) {
                    return;
                }
                let got = self.read();
                assert!(!matches!(got, Got::Gone | Got::Closed(..)), "{got:?}");
                let over = matches!(got, Got::Frame { kind: CLOSE, id: of, .. } if of == id);
                self.later.push_back(got);
                if over {
                    return;
                }
                continue;
            }
            let count = credit.min(bytes.len() - at);
            self.send(DATA, id, &bytes[at..at + count]);
            at += count;
        }
    }

    pub fn send(&mut self, kind: u8, id: u32, body: &[u8]) {
        if kind == DATA {
            let credit = self.credit.entry(id).or_insert(65_536);
            *credit = credit.saturating_sub(body.len());
        }
        self.raw(0x82, &[&[kind][..], &id.to_be_bytes(), body].concat());
    }

    pub fn open(&mut self, id: u32, what: Value) {
        self.send(OPEN, id, what.to_string().as_bytes());
    }

    /// The next thing the server says, whatever it is.
    pub fn next(&mut self) -> Got {
        let got = self.later.pop_front();
        got.unwrap_or_else(|| self.read())
    }

    fn read(&mut self) -> Got {
        let mut head = [0u8; 2];
        if self.stream.read_exact(&mut head).is_err() {
            return Got::Gone;
        }
        assert_eq!(head[1] & 0x80, 0, "a server does not mask");
        let len = match head[1] {
            126 => {
                let mut long = [0u8; 2];
                self.stream.read_exact(&mut long).unwrap();
                usize::from(u16::from_be_bytes(long))
            }
            127 => {
                let mut long = [0u8; 8];
                self.stream.read_exact(&mut long).unwrap();
                usize::try_from(u64::from_be_bytes(long)).unwrap()
            }
            short => usize::from(short),
        };
        let mut body = vec![0; len];
        if self.stream.read_exact(&mut body).is_err() {
            return Got::Gone;
        }
        match head[0] {
            0x82 => {
                let (kind, id) = (body[0], u32::from_be_bytes(body[1..5].try_into().unwrap()));
                let body = body.split_off(5);
                if kind == WINDOW {
                    *self.credit.entry(id).or_insert(65_536) += u32::from_be_bytes(body[..].try_into().unwrap()) as usize;
                }
                if kind == DATA && self.gives_credit {
                    // As the script does it: half of the credit at once.
                    let owed = self.owed.entry(id).or_insert(0);
                    *owed += body.len();
                    if *owed >= 32_768 {
                        let count = std::mem::take(owed) as u32;
                        self.send(WINDOW, id, &count.to_be_bytes());
                    }
                }
                Got::Frame { kind, id, body }
            }
            0x88 => Got::Closed(u16::from_be_bytes([body[0], body[1]]), String::from_utf8(body[2..].to_vec()).unwrap()),
            0x89 => Got::Ping,
            0x8A => Got::Pong(body),
            other => panic!("a frame of the kind {other:#x}"),
        }
    }

    /// The next frame of a stream; credit is passed over.
    pub fn of(&mut self, wanted: u32) -> (u8, Vec<u8>) {
        loop {
            match self.next() {
                Got::Frame { kind: WINDOW, .. } | Got::Ping => {}
                Got::Frame { kind, id, body } if id == wanted => return (kind, body),
                Got::Frame { .. } => {}
                other => panic!("{other:?} instead of stream {wanted}"),
            }
        }
    }

    /// The error a stream was closed with; what came before is passed over.
    pub fn error_of(&mut self, id: u32) -> Value {
        loop {
            if let (CLOSE, body) = self.of(id) {
                return if body.is_empty() { json!({}) } else { serde_json::from_slice(&body).unwrap() };
            }
        }
    }

    /// The bytes of a stream until `enough` says so.
    pub fn bytes_until(&mut self, id: u32, enough: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let mut out = Vec::new();
        while !enough(&out) {
            match self.of(id) {
                (DATA, bytes) => out.extend(bytes),
                (OPENED, _) => {}
                (kind, body) => panic!("frame {kind}: {}", String::from_utf8_lossy(&body)),
            }
        }
        out
    }

    /// How the socket ends.
    pub fn end(&mut self) -> Got {
        loop {
            match self.next() {
                Got::Frame { .. } | Got::Ping | Got::Pong(_) => {}
                end => return end,
            }
        }
    }
}

/// The MySQL side of a page: packets on one stream.
pub struct Sql<'a, S: Read + Write> {
    pub page: &'a mut Page<S>,
    pub id: u32,
    held: Vec<u8>,
}

impl<'a, S: Read + Write> Sql<'a, S> {
    pub fn open(page: &'a mut Page<S>, id: u32) -> Sql<'a, S> {
        page.open(id, json!({ "kind": "sql" }));
        let mut sql = Sql { page, id, held: Vec::new() };
        assert_eq!(sql.packet()[0], 10);
        let mut hello = 0x000E_A30Fu32.to_le_bytes().to_vec();
        hello.extend_from_slice(&[0; 28]);
        hello.extend_from_slice(b"\0\0wordpress\0mysql_native_password\0");
        sql.write(1, &hello);
        assert_eq!(sql.packet()[0], 0);
        sql
    }

    /// A stream that is signed in already.
    pub fn again(page: &'a mut Page<S>, id: u32) -> Sql<'a, S> {
        Sql { page, id, held: Vec::new() }
    }

    pub fn write(&mut self, seq: u8, payload: &[u8]) {
        let len = payload.len().to_le_bytes();
        let bytes = [&[len[0], len[1], len[2], seq], payload].concat();
        self.page.send_all(self.id, &bytes);
    }

    pub fn packet(&mut self) -> Vec<u8> {
        loop {
            if let Some(head) = self.held.get(..4) {
                let len = usize::from(head[0]) | usize::from(head[1]) << 8 | usize::from(head[2]) << 16;
                if self.held.len() >= 4 + len {
                    let rest = self.held.split_off(4 + len);
                    return std::mem::replace(&mut self.held, rest).split_off(4);
                }
            }
            match self.page.of(self.id) {
                (DATA, bytes) => self.held.extend(bytes),
                (OPENED, _) => {}
                (kind, body) => panic!("frame {kind}: {}", String::from_utf8_lossy(&body)),
            }
        }
    }

    pub fn ask(&mut self, text: &str) {
        self.write(0, &[b"\x03", text.as_bytes()].concat());
    }

    /// The answer to a text: the cells of its rows as texts, or the number and the text of the error.
    pub fn answer(&mut self) -> Result<Vec<Vec<Option<String>>>, (u16, String)> {
        let first = self.packet();
        match first[0] {
            0 => return Ok(Vec::new()),
            0xFF => return Err((u16::from_le_bytes([first[1], first[2]]), String::from_utf8_lossy(&first[9..]).into_owned())),
            _ => {}
        }
        for _ in 0..=first[0] {
            self.packet();
        }
        let mut rows = Vec::new();
        loop {
            let row = self.packet();
            if row[0] == 0xFE && row.len() == 5 {
                return Ok(rows);
            }
            let (mut at, mut cells) = (0, Vec::new());
            while at < row.len() {
                let (len, size) = match row[at] {
                    0xFB => {
                        cells.push(None);
                        at += 1;
                        continue;
                    }
                    0xFC => (usize::from(row[at + 1]) | usize::from(row[at + 2]) << 8, 3),
                    0xFD => (usize::from(row[at + 1]) | usize::from(row[at + 2]) << 8 | usize::from(row[at + 3]) << 16, 4),
                    short => (usize::from(short), 1),
                };
                cells.push(Some(String::from_utf8_lossy(&row[at + size..at + size + len]).into_owned()));
                at += size + len;
            }
            rows.push(cells);
        }
    }

    pub fn query(&mut self, text: &str) -> Result<Vec<Vec<Option<String>>>, (u16, String)> {
        self.ask(text);
        self.answer()
    }
}

pub fn until(what: &str, check: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}
