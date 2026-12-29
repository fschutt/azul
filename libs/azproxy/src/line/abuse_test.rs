//! What a stranger tries: each test is a finding of the review of 22 December 2026 (landing/ci-wip-line-2-26232ff4ec-abuse.md) and was red before
//! its fix. None of them sends more than 20 MB, and all of it stays on this computer.

use std::{
    io::Write,
    net::{TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

use super::{
    bed::*,
    counts::Part,
    plan::{Plan, Who as Allowed},
    *,
};
use crate::relay::store::RelayConfig;

/// A command of MySQL as one packet.
fn packet(payload: &[u8]) -> Vec<u8> {
    let len = payload.len().to_le_bytes();
    [&[len[0], len[1], len[2], 0][..], payload].concat()
}

/// The memory of this process in bytes (Linux).
fn resident() -> usize {
    let text = std::fs::read_to_string("/proc/self/statm").expect("Linux");
    text.split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4096
}

/// Finding 1. A prepared call of 2 KB is kept as 1,024 values of 32 bytes: it counts as what it takes, and a stream has an end.
#[test]
fn p1_what_a_stranger_keeps_counts_as_the_memory_it_takes() {
    let running = Bed::default().start();
    let mut page = Page::new(&running, None);
    let text = format!("CALL az_a({}0)", "0,".repeat(1_023));
    let prepare = packet(&[&b"\x16"[..], text.as_bytes()].concat());
    for id in 1..=8 {
        drop(Sql::open(&mut page, id));
    }
    let before = resident();
    let mut made = 0;
    'all: for id in 1..=8u32 {
        for _ in 0..256 {
            let mut sql = Sql::again(&mut page, id);
            sql.page.send_all(id, &prepare);
            if sql.packet()[0] != 0 {
                continue 'all;
            }
            made += 1;
        }
    }
    let (counted, taken) = (running.sites.line().held(), resident().saturating_sub(before));
    println!("p1: {made} prepared, counted {counted} bytes, taken {taken} bytes");
    assert!(made < 8 * 40 && counted > made * 32 * 1_024 && taken < counted * 3, "{made} prepared, counted {counted} bytes, taken {taken} bytes");
}

/// Finding 2. 13,107 commands of 5 bytes that nobody answers, in one frame of 64 KB. What holds the turns is
/// `a_flood_of_small_commands_is_worked_off_in_turns` in sql_test.rs; this one shows that such a stream is worked off at all.
#[test]
fn p2_commands_without_an_answer_cost_what_they_weigh() {
    let running = Bed { most: Most { hands: 1, ..Most::default() }, ..Bed::default() }.start();
    let mut loud = Page::new(&running, None);
    drop(Sql::open(&mut loud, 1));
    let commands = packet(b"\x19").repeat(13_107);
    let began = Instant::now();
    for _ in 0..64 {
        loud.send_all(1, &commands);
    }
    loud.raw(0x89, b"done");
    loop {
        match loud.next() {
            Got::Pong(_) => break,
            Got::Closed(..) | Got::Gone => panic!("the socket ended"),
            _ => {}
        }
    }
    let took = began.elapsed();
    println!("p2: 4 MB of small commands took {took:?}");
    assert!(took < Duration::from_secs(8), "4 MB of small commands took {took:?}");
}

/// What the test p3 is doing.
#[derive(Debug)]
enum Step {
    Sends,
    Waits,
    Judges,
}

/// How far the test p3 has come. It failed once on a slow computer, inside a helper, and the message did not say where. Now a failure prints for
/// example: `p3 stopped in the step Sends: piece 7, 4012 answers, 12.3s after the begin, 20.0s after the last frame`. A connection that was closed
/// ends the test at once, and a server that is silent ends it after 20 seconds, so the last number tells the two apart.
struct Way {
    step: Step,
    pieces: usize,
    answers: usize,
    began: Instant,
    heard: Instant,
}

impl Drop for Way {
    fn drop(&mut self) {
        if thread::panicking() {
            let Way { step, pieces, answers, began, heard } = self;
            println!("p3 stopped in the step {step:?}: piece {pieces}, {answers} answers, {:.1?} after the begin, {:.1?} after the last frame", began.elapsed(), heard.elapsed());
        }
    }
}

/// Finding 3. A transaction whose stream always has a command that is refused before the database is never looked at.
#[test]
fn p3_a_transaction_ends_after_its_time_whatever_else_is_sent() {
    let running = Bed::default().start();
    running.sign_in("ann", person("ann", 7));
    let mut page = Page::new(&running, Some("ann"));
    let mut sql = Sql::open(&mut page, 1);
    sql.query("BEGIN").unwrap();
    sql.query(&format!("CALL az_{}('x', 0)", handle(1))).unwrap();
    let batch = packet(b"\x03CALL az_nope()").repeat(1_000);
    let began = Instant::now();
    let mut way = Way { step: Step::Sends, pieces: 0, answers: 0, began, heard: began };
    let mut held = Vec::new();
    while began.elapsed() < crate::relay::TRANSACTION_TIME + Duration::from_secs(4) {
        // Three pieces are on their way at any time: a new one goes out for each 1,000 answers.
        while way.pieces < 3 + way.answers / 1_000 {
            (way.step, way.pieces) = (Step::Sends, way.pieces + 1);
            page.send_all(1, &batch);
        }
        way.step = Step::Waits;
        match page.of(1) {
            (DATA, bytes) => held.extend(bytes),
            (CLOSE, _) => break,
            _ => {}
        }
        way.heard = Instant::now();
        let mut at = 0;
        while let Some(head) = held.get(at..at + 4) {
            let len = 4 + usize::from(head[0]) + (usize::from(head[1]) << 8);
            if held.len() < at + len {
                break;
            }
            at += len;
            way.answers += 1;
        }
        held.drain(..at);
    }
    way.step = Step::Judges;
    let ended = running.asked().contains(&"CLOSED".to_string());
    println!("p3: after {:?} the transaction has ended: {ended}", began.elapsed());
    assert!(ended, "the transaction is still open {:?} after its begin", began.elapsed());
}

/// The page of these tests itself: on a slow computer the stream closes while a piece waits for credit, and the next piece waited for ever.
#[test]
fn the_page_of_the_tests_sends_nothing_more_on_a_stream_that_was_closed() {
    let running = Bed::default().start();
    let mut page = Page::new(&running, None);
    drop(Sql::open(&mut page, 1));
    let much = [packet(b"\x01"), packet(b"\x03SELECT 1").repeat(20_000)].concat();
    (0..3).for_each(|_| page.send_all(1, &much));
    assert_eq!(page.of(1).0, CLOSE);
}

/// A frame with an empty mask; an error of the socket is no matter.
fn frame(stream: &mut TcpStream, kind: u8, id: u32, body: &[u8]) {
    let payload = [&[kind][..], &id.to_be_bytes(), body].concat();
    let mut out = vec![0x82u8];
    match payload.len() {
        len @ 0..=125 => out.push(0x80 | len as u8),
        len => out.extend_from_slice(&[0xFE, (len >> 8) as u8, len as u8]),
    }
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&payload);
    let _ = stream.write_all(&out);
}

/// A socket with 16 streams, on each of which a command of 200,000 bytes has begun and does not end.
fn collects(running: &Running, address: [u8; 4]) -> TcpStream {
    let mut stream = running.connect_from(address);
    let _ = stream.write_all(upgrade(&format!("http://{HOST}"), "azl.v1").as_bytes());
    let _ = read_head(&mut stream);
    let mut login = 0x000E_A30Fu32.to_le_bytes().to_vec();
    login.extend_from_slice(&[0; 28]);
    login.extend_from_slice(b"\0\0wordpress\0mysql_native_password\0");
    let mut bytes = packet(&login);
    bytes.extend_from_slice(&[0x40, 0x0D, 0x03, 0, 3]);
    bytes.resize(60_000, b'a');
    for id in 1..=16u32 {
        frame(&mut stream, OPEN, id, br#"{"kind":"sql"}"#);
        frame(&mut stream, DATA, id, &bytes);
    }
    stream
}

struct Ends<'a>(&'a AtomicBool);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Finding 4a. One address fills the memory of the line and keeps it full.
#[test]
fn p4_one_stranger_does_not_stop_the_statements_of_everybody() {
    const HELD: usize = 64_000_000;
    let running = Bed { balancer: true, most: Most { held: HELD, connects: Rates { address: 100_000, ..Most::default().connects }, ..Most::default() }, ..Bed::default() }.start();
    let (over, rests) = (AtomicBool::new(false), AtomicBool::new(false));
    let (good, busy) = thread::scope(|scope| {
        let _ends = Ends(&over);
        scope.spawn(|| {
            let mut pages = Vec::new();
            while !over.load(Ordering::SeqCst) {
                // While he rests he opens nothing and closes nothing.
                if !rests.load(Ordering::SeqCst) {
                    if pages.len() > 80 {
                        pages.clear();
                    }
                    pages.push(collects(&running, [198, 51, 100, 7]));
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let mut near = Page::on(running.connect_from([198, 51, 100, 7]), "http", None);
        let mut page = Page::on(running.connect_from([192, 0, 2, 1]), "http", None);
        let mut sql = Sql::open(&mut page, 1);
        until("the part of the stranger is full", || running.sites.line().held() >= HELD / 32);
        let (mut good, mut busy) = (0, 0);
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            match sql.query(&format!("CALL az_{}('a')", handle(0))) {
                Ok(_) => good += 1,
                Err(_) => busy += 1,
            }
            thread::sleep(Duration::from_millis(20));
        }
        // The sockets that hold the memory have ended, and not the quiet one beside them.
        near.raw(0x89, b"x");
        assert_eq!(near.next(), Got::Pong(b"x".to_vec()));
        // He keeps what he has open: what is over his part, the proxy itself takes back at its next tick.
        rests.store(true, Ordering::SeqCst);
        until("what the stranger had too much of is taken back", || running.sites.line().held() < HELD / 8);
        (good, busy)
    });
    println!("p4: {good} statements ran, {busy} were refused");
    assert!(busy * 10 <= good, "{good} statements ran, {busy} were refused");
}

/// Finding 4b. The limits as `Most::within` makes them for a proxy in a container with 1,400 files.
#[test]
fn p5_one_address_does_not_take_the_sockets_of_every_site() {
    let most = Most { connects: Rates { address: 10_000, ..Most::default().connects }, ..Most::within(Some(1_400), 1_024) };
    let all = most.sockets;
    let running = Bed { most, balancer: true, ..Bed::default() }.start();
    running.sites.add("other.example.org", Arc::clone(&running.shared));
    running.sites.line().switch("other.example.org", true);
    let ask = |address: [u8; 4], head: String| {
        let mut stream = running.connect_from(address);
        stream.write_all(head.as_bytes()).unwrap();
        (read_head(&mut stream), stream)
    };
    let sockets: Vec<_> = (0..all).map(|_| ask([198, 51, 100, 7], upgrade(&format!("http://{HOST}"), "azl.v1"))).collect();
    thread::sleep(Duration::from_millis(500));
    let (answer, mut stream) = ask([192, 0, 2, 1], upgrade(&format!("http://{HOST}"), "azl.v1").replace(HOST, "other.example.org"));
    println!("p5: {} sockets of one address, the other site says {:?}", sockets.len(), answer.lines().next());
    let mut head = [0u8; 1];
    std::io::Read::read_exact(&mut stream, &mut head).unwrap();
    assert!(answer.starts_with("HTTP/1.1 101 ") && head == [0x82], "a frame and no close: {answer}");
    assert_eq!(running.sites.line().sockets(), all / 8 + 1);
}

/// Finding 5. Tiny datagrams: so many go out in a second and no more, and each counts with the headers that it has on the way.
#[test]
fn p6_small_datagrams_are_few_and_count_as_what_they_are_on_the_way() {
    let bed = |port: u16, bytes: u64| {
        let most = Most { reach_bytes: Rates { address: bytes, ..Most::default().reach_bytes }, ..Most::default() };
        Bed { most, plan: Plan { udp: vec![target("time", port, Allowed::Anyone)], ..Plan::default() }, allowed: |_| true, database: false, ..Bed::default() }.start()
    };
    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    server.set_read_timeout(Some(Duration::from_millis(700))).unwrap();
    let running = bed(server.local_addr().unwrap().port(), 1_000_000);
    let mut page = Page::new(&running, None);
    page.open(1, json!({ "kind": "udp", "name": "time" }));
    assert_eq!(page.of(1).0, OPENED);
    let began = Instant::now();
    (0..15_000).for_each(|_| page.send(DATA, 1, b"x"));
    let mut buffer = [0; 10];
    let came = std::iter::from_fn(|| server.recv(&mut buffer).ok()).count() as u64;
    let seconds = began.elapsed().as_secs() + 2;
    assert!((100..=200 * seconds).contains(&came), "{came} of 15,000 in {seconds} s");
    // 100 of one byte are 4,100 bytes.
    let running = bed(server.local_addr().unwrap().port(), 4_000);
    let mut page = Page::new(&running, None);
    page.open(1, json!({ "kind": "udp", "name": "time" }));
    (0..150).for_each(|_| page.send(DATA, 1, b"x"));
    assert_eq!(page.error_of(1)["error"], "AZ_LIMIT");
}

/// Finding 6. The plain listener gives every host to the only site.
#[test]
fn p7_a_host_that_is_no_site_leaves_nothing_behind() {
    let running = Bed::default().start();
    for number in 0..200 {
        let head = upgrade(&format!("http://{HOST}"), "azl.v1").replace(HOST, &format!("h{number}.example.com"));
        assert_eq!(running.refused(&head).0, "404");
    }
    let known = running.sites.line().sites.lock().unwrap().len();
    assert_eq!(known, 1, "the line keeps something for each host that was ever named");
}

/// Finding 7a.
#[test]
fn p8_who_may_not_write_uses_up_no_transaction_of_the_site() {
    let most = Most { transactions: Rates { site: 5, ..Most::default().transactions }, ..Most::default() };
    let running = Bed { most, ..Bed::default() }.start();
    running.sign_in("ann", person("ann", 7));
    let mut stranger = Page::new(&running, None);
    let mut sql = Sql::open(&mut stranger, 1);
    for _ in 0..5 {
        assert_eq!(sql.query("BEGIN").unwrap_err().0, 1142);
    }
    let mut page = Page::new(&running, Some("ann"));
    assert_eq!(Sql::open(&mut page, 1).query("BEGIN"), Ok(vec![]));
}

/// Finding 7b. The same sign-in with the token of now and the one of five minutes ago.
#[test]
fn p9_a_newer_token_is_not_another_visitor() {
    let running = Bed::default().start();
    running.sign_in("one", person("ann", 7));
    running.sign_in("two", VisitorClaims { token: b"ann.2".to_vec(), ..person("ann", 7) });
    let (mut first, mut second) = (Page::new(&running, Some("one")), Page::new(&running, Some("two")));
    assert_eq!(Sql::open(&mut first, 1).query("BEGIN"), Ok(vec![]));
    assert_eq!(Sql::open(&mut second, 1).query("BEGIN").map_err(|(number, _)| number), Err(1205), "one at the same moment");
}

/// Finding 8. A text that is refused is counted nowhere.
#[test]
fn p10_texts_that_are_refused_count_as_statements() {
    let running = Bed { config: RelayConfig { browser_text: true, stmts_per_10s: 5, ..Bed::default().config }, ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    let mut sql = Sql::open(&mut page, 1);
    let numbers: Vec<u16> = (0..200).map(|guess| sql.query(&format!("SELECT id FROM t WHERE kind = 'guess {guess}' AND a = 5 LIMIT 10")).unwrap_err().0).collect();
    assert!(numbers.contains(&1226), "200 guesses, and no limit");
}

/// Second look, N1. The name of the database in the sign-in is kept as long as the stream.
#[test]
fn p11_the_name_of_the_database_is_short_or_counts() {
    let running = Bed::default().start();
    let mut page = Page::new(&running, None);
    let name = "a".repeat(15_000);
    let mut login = 0x000E_A30Fu32.to_le_bytes().to_vec();
    login.extend_from_slice(&[0; 28]);
    login.extend_from_slice(b"\0\0");
    login.extend_from_slice(name.as_bytes());
    login.extend_from_slice(b"\0mysql_native_password\0");
    let mut kept = 0;
    for id in 1..=32u32 {
        page.open(id, json!({ "kind": "sql" }));
        let mut sql = Sql::again(&mut page, id);
        assert_eq!(sql.packet()[0], 10);
        sql.write(1, &login);
        if sql.packet()[0] != 0 {
            // Refused: nothing is kept.
            return;
        }
        kept += sql.query("SELECT DATABASE()").unwrap()[0][0].as_ref().map_or(0, String::len);
    }
    let counted = running.sites.line().held();
    println!("p11: {kept} bytes of names are kept, {counted} bytes are counted");
    assert!(kept <= 32 * 64 || counted >= kept, "{kept} bytes of names are kept, {counted} bytes are counted");
}

/// Second look, N2. Four addresses have exactly the part of a site when four sites have a line: they fill it, and the others go on.
#[test]
fn p12_four_addresses_do_not_stop_the_statements_of_a_site() {
    // A socket with one prepared call of 1,024 values: 33,025 bytes and a little, counted in steps of 4,096.
    const SOCKET: usize = 36_864;
    const EACH: usize = 28;
    let most = Most { held: 16 * EACH * SOCKET, connects: Rates { address: 100_000, ..Most::default().connects }, ..Most::default() };
    let running = Bed { balancer: true, most, ..Bed::default() }.start();
    for other in ["a.example.org", "b.example.org", "c.example.org"] {
        running.sites.line().switch(other, true);
    }
    let prepare = packet(&[&b"\x16"[..], format!("CALL az_a({}0)", "0,".repeat(1_023)).as_bytes()].concat());
    let fill = |address: [u8; 4]| {
        let mut page = Page::on(running.connect_from(address), "http", None);
        let mut sql = Sql::open(&mut page, 1);
        sql.page.send_all(1, &prepare);
        assert_eq!(sql.packet()[0], 0);
        page
    };
    let has = |address: [u8; 4]| running.sites.line().core.shares.of(&Part::From(Who::Address(address.into()))).bytes;
    let addresses: Vec<[u8; 4]> = (1..=4).map(|last| [198, 51, 100, last]).collect();
    let mut pages: Vec<Page> = addresses.iter().flat_map(|address| (0..EACH).map(|_| fill(*address)).collect::<Vec<_>>()).collect();
    until("the part of the site is full", || running.sites.line().held() >= 4 * EACH * SOCKET);
    let over = AtomicBool::new(false);
    let (good, busy) = thread::scope(|scope| {
        let _ends = Ends(&over);
        scope.spawn(|| {
            while !over.load(Ordering::SeqCst) {
                for address in &addresses {
                    if has(*address) + SOCKET <= EACH * SOCKET {
                        pages.push(fill(*address));
                    }
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        let mut page = Page::on(running.connect_from([192, 0, 2, 1]), "http", None);
        let mut sql = Sql::open(&mut page, 1);
        let (mut good, mut busy) = (0, 0);
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            match sql.query(&format!("CALL az_{}('a')", handle(0))) {
                Ok(_) => good += 1,
                Err(_) => busy += 1,
            }
            thread::sleep(Duration::from_millis(20));
        }
        (good, busy)
    });
    println!("p12: {good} statements ran, {busy} were refused");
    assert!(busy * 10 <= good, "{good} statements ran, {busy} were refused");
}

/// A page of a visitor at `address`, given as IPv4 on a bed with a balancer.
fn at(running: &Running, last: u8, token: Option<&str>) -> Page {
    Page::on(running.connect_from([192, 0, 2, last]), "http", token)
}

/// An honest page at an address of its own keeps its socket and its large answers while others fill the part of the site.
#[test]
fn an_honest_page_does_not_pay_for_the_ones_that_fill_a_site() {
    const HELD: usize = 64_000_000;
    let answer = |_: &str, _: &[crate::relay::backend::BindValue]| Ok(rows(&["a"], vec![vec![crate::relay::backend::BindValue::Text("x".repeat(100_000))]; 4]));
    let running = Bed { balancer: true, answer: Box::new(answer), most: Most { held: HELD, connects: Rates { address: 100_000, ..Most::default().connects }, ..Most::default() }, ..Bed::default() }.start();
    for other in ["a.example.org", "b.example.org", "c.example.org"] {
        running.sites.line().switch(other, true);
    }
    let mut honest = at(&running, 1, None);
    let mut sql = Sql::open(&mut honest, 1);
    // Each stranger holds 3 MB of the 4 MB that an address may have; six of them are over the 16 MB of the site.
    let _strangers: Vec<_> = (1..=6u8).flat_map(|last| (0..3).map(|_| collects(&running, [198, 51, 100, last])).collect::<Vec<_>>()).collect();
    until("the part of the site is used", || running.sites.line().held() > HELD / 5);
    for _ in 0..20 {
        assert_eq!(sql.query(&format!("CALL az_{}('a')", handle(3))).unwrap().len(), 4);
    }
    until("the strangers are back inside it", || running.sites.line().held() <= HELD / 4 + 1_000_000);
}

/// With two sites one of them has half of the sockets, and what it has too many of are not taken from the other.
#[test]
fn a_site_has_its_part_of_the_sockets() {
    let running = Bed { balancer: true, most: Most { sockets: 8, ..Most::default() }, ..Bed::default() }.start();
    running.sites.add("other.example.org", Arc::clone(&running.shared));
    running.sites.line().switch("other.example.org", true);
    let _pages: Vec<Page> = (1..=4).map(|last| at(&running, last, None)).collect();
    let ask = |last: u8, host: &str| {
        let mut stream = running.connect_from([192, 0, 2, last]);
        stream.write_all(upgrade(&format!("http://{HOST}"), "azl.v1").replace(HOST, host).as_bytes()).unwrap();
        (read_head(&mut stream).split(' ').nth(1).unwrap().to_string(), stream)
    };
    assert_eq!(ask(9, HOST).0, "503");
    let _other: Vec<_> = (10..14).map(|last| ask(last, "other.example.org")).inspect(|(status, _)| assert_eq!(status, "101")).collect();
    until("both have theirs", || running.sites.line().sockets() == 8);
    // Switched off, the other one's part is free again.
    running.sites.line().switch("other.example.org", false);
    until("they have ended", || running.sites.line().sockets() == 4);
    let _more = at(&running, 9, None);
}

/// People who have signed in behind one address have more sockets together than strangers there.
#[test]
fn an_office_behind_one_address_has_room() {
    let running = Bed { most: Most { sockets_of_address: 2, sockets_of_people: 5, ..Most::default() }, ..Bed::default() }.start();
    let _strangers = (Page::new(&running, None), Page::new(&running, None));
    assert_eq!(running.refused(&upgrade(&format!("http://{HOST}"), "azl.v1")).1, Some(4429));
    let names = ["ann", "bob", "cem", "dee", "eve", "fay"];
    names.iter().for_each(|name| running.sign_in(name, person(name, 1)));
    let _people: Vec<Page> = names[..5].iter().map(|name| Page::new(&running, Some(name))).collect();
    assert_eq!(running.refused(&upgrade(&format!("http://{HOST}"), "azl.v1, azl.token.fay")).1, Some(4429));
}

/// The places and rates of a /48 are four times the ones of one address in it.
#[test]
fn a_network_of_ipv6_is_not_as_many_visitors_as_it_has_addresses() {
    let whose = |text: &str| Whose::of(&VisitorClaims::anonymous(), Some(text.parse().unwrap()));
    let line = Line::new(Most { sockets_of_address: 2, ..Most::default() }, Outside::default());
    let hold = |text: &str| line.core.near.hold("socket", &whose(text).near(line.core.most.sockets_of_address));
    let held: Vec<_> = (0..20).filter_map(|net| hold(&format!("2001:db8:1:{net:x}::1"))).collect();
    assert_eq!(held.len(), 8);
    assert!(hold("2001:db8:2::1").is_some() && hold("192.0.2.1").is_some());
    let rates = whose("2001:db8:1::1").rates(line.core.most.connects);
    assert_eq!(rates.iter().map(|(_, rate)| rate.most).collect::<Vec<_>>(), [200, 800, 12_000]);
    let parts = whose("2001:db8:1::1").parts(&"a".into());
    assert_eq!(parts.iter().map(|part| line.core.share(part) * 16 / line.core.most.held).collect::<Vec<_>>(), [16, 1, 4]);
}

/// Two for an address, whoever they are, and the third waits.
#[test]
fn an_address_has_two_transactions() {
    let running = Bed { balancer: true, ..Bed::default() }.start();
    ["ann", "bob", "cem", "dee"].iter().for_each(|name| running.sign_in(name, person(name, 1)));
    let begin = |page: &mut Page| Sql::open(page, 1).query("BEGIN").map_err(|(number, _)| number);
    let mut pages = [at(&running, 1, Some("ann")), at(&running, 1, Some("bob")), at(&running, 1, Some("cem")), at(&running, 2, Some("dee"))];
    let answers: Vec<_> = pages.iter_mut().map(begin).collect();
    assert_eq!(answers, [Ok(vec![]), Ok(vec![]), Err(1205), Ok(vec![])]);
}

/// The three ways an SQL stream can stand still, and the one that is none.
#[test]
fn a_stream_that_stands_still_ends() {
    let times = Times { login: Duration::from_secs(2), input: Duration::from_secs(2), quiet: Duration::from_secs(5), ..Most::default().times };
    let slow = |_: &str, _: &[crate::relay::backend::BindValue]| {
        thread::sleep(Duration::from_secs(4));
        Ok(rows(&["a"], vec![]))
    };
    let running = Bed { most: Most { times, ..Most::default() }, answer: Box::new(slow), ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    let began = Instant::now();
    page.open(1, json!({ "kind": "sql" }));
    assert_eq!(page.error_of(1)["error"], "AZ_TIMEOUT", "no sign-in");
    assert!(began.elapsed() >= Duration::from_secs(2));
    drop(Sql::open(&mut page, 2));
    page.send(DATA, 2, &[0x40, 0x0D, 0x03, 0, 3, b'S']);
    assert_eq!(page.error_of(2)["error"], "AZ_TIMEOUT", "a command that does not end");
    drop(Sql::open(&mut page, 3));
    let began = Instant::now();
    assert_eq!(page.error_of(3)["error"], "AZ_TIMEOUT", "silence");
    assert!(began.elapsed() >= Duration::from_secs(4));
    // Four statements at once, three at the gate: the fourth is whole and waits 4 s for its place, longer than a command may take to come.
    for id in 4..=7 {
        drop(Sql::open(&mut page, id));
    }
    for id in 4..=7 {
        Sql::again(&mut page, id).ask(&format!("CALL az_{}('a')", handle(0)));
    }
    let mut answered = std::collections::BTreeSet::new();
    while answered.len() < 4 {
        match page.next() {
            Got::Frame { kind: DATA, id, .. } => drop(answered.insert(id)),
            Got::Frame { kind: CLOSE, id, body } => panic!("stream {id}: {}", String::from_utf8_lossy(&body)),
            Got::Frame { .. } | Got::Ping => {}
            other => panic!("{other:?}"),
        }
    }
}

/// A visitor who leaves the group that may use a target loses the stream to it, not only the right to open another.
#[test]
fn who_leaves_a_group_loses_its_connections() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let times = Times { token: Duration::from_secs(1), ..Most::default().times };
    let plan = Plan { tcp: vec![target("far", port, Allowed::Group("staff".into()))], ..Plan::default() };
    let running = Bed { most: Most { times, ..Most::default() }, plan, allowed: |_| true, database: false, ..Bed::default() }.start();
    let of = |group: &str| {
        let mut ann = person("ann", 7);
        ann.claims.insert("user.group".into(), crate::sqlgate::normalize::Value::Bytes(group.into()));
        ann
    };
    running.sign_in("ann", of("staff"));
    let mut page = Page::new(&running, Some("ann"));
    page.open(1, json!({ "kind": "tcp", "name": "far" }));
    assert_eq!(page.of(1).0, OPENED);
    running.sign_in("ann", of("guests"));
    assert_eq!(page.error_of(1)["error"], "AZ_DENIED");
}
