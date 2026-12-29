use std::{
    io::{Read, Write},
    net::{IpAddr, TcpListener, TcpStream, UdpSocket},
    sync::atomic::AtomicBool,
};

use serde_json::json;

use super::super::{bed::*, plan::{Plan, Who as Allowed}, Most, Rates, Times};
use super::*;
use crate::relay::backend::BindValue;

fn seconds(number: u64) -> Duration {
    Duration::from_secs(number)
}

fn times() -> Times {
    Most::default().times
}

fn anywhere(_: IpAddr) -> bool {
    true
}

/// A server for TCP on this computer; each connection is served by `serve`.
fn far(serve: fn(TcpStream)) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || serve(stream));
        }
    });
    port
}

fn tcp(port: u16) -> Bed {
    Bed { plan: Plan { tcp: vec![target("far", port, Allowed::Anyone)], ..Plan::default() }, allowed: anywhere, database: false, ..Bed::default() }
}

#[test]
fn a_large_answer_on_one_stream_does_not_hold_up_another() {
    let running = Bed { answer: Box::new(|sql, args| Ok(rows(&["a"], if sql.contains("big") { vec![vec![BindValue::Text("x".repeat(100_000))]; 30] } else { vec![args.to_vec()] }))), ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    page.gives_credit = false;
    drop(Sql::open(&mut page, 1));
    drop(Sql::open(&mut page, 2));
    let query = |text: String| [&(text.len() as u32 + 1).to_le_bytes()[..3], &[0, 3], text.as_bytes()].concat();
    page.send(DATA, 1, &query(format!("CALL az_{}('a')", handle(3))));
    // Nobody reads the large one: it stops at its credit, and nothing but it stops.
    let mut large = 0;
    while large < 60_000 {
        let (kind, bytes) = page.of(1);
        assert_eq!(kind, DATA);
        large += bytes.len();
    }
    for round in 0..20 {
        page.send(DATA, 2, &query(format!("CALL az_{}('small {round}')", handle(0))));
        let mut small = Vec::new();
        while !small.ends_with(&[5, 0xFE, 0, 0, 2, 0][1..]) {
            match page.next() {
                Got::Frame { kind: DATA, id: 2, body } => small.extend(body),
                Got::Frame { kind: DATA, id: 1, body } => large += body.len(),
                Got::Frame { kind: WINDOW, .. } => {}
                other => panic!("{other:?}"),
            }
        }
        page.send(WINDOW, 2, &(small.len() as u32).to_be_bytes());
    }
    assert_eq!(large, 65_536 - 86 - 11, "exactly its credit, less the greeting and the answer to the sign-in");
    // With credit the rest comes.
    page.send(WINDOW, 1, &4_000_000u32.to_be_bytes());
    while large < 3_000_000 {
        let (kind, bytes) = page.of(1);
        assert_eq!(kind, DATA);
        large += bytes.len();
    }
}

#[test]
fn a_page_that_never_reads_loses_the_stream_and_then_the_socket() {
    let running = Bed { most: Most { times: Times { stall: seconds(1), ..times() }, ..Most::default() }, answer: Box::new(|_, _| Ok(rows(&["a"], vec![vec![BindValue::Text("x".repeat(100_000))]; 30]))), ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    page.gives_credit = false;
    let mut sql = Sql::open(&mut page, 1);
    sql.ask(&format!("CALL az_{}('a')", handle(3)));
    assert_eq!(page.error_of(1)["error"], "AZ_TIMEOUT");
    until("its bytes are gone", || running.sites.line().held() < 200_000);
    // It gives credit and does not read the socket: the system's buffers are full, and the connection ends.
    let mut page = Page::new(&running, None);
    page.gives_credit = false;
    for id in 1..=8 {
        let mut sql = Sql::open(&mut page, id);
        sql.ask(&format!("CALL az_{}('a')", handle(3)));
    }
    // A system may hold more for one connection than all eight answers, if it is let.
    rustix::net::sockopt::set_socket_recv_buffer_size(&page.stream, 4096).unwrap();
    for id in 1..=8 {
        page.send(WINDOW, id, &100_000_000u32.to_be_bytes());
    }
    until("the socket is gone", || running.sites.line().sockets() == 1);
}

#[test]
fn a_connection_goes_where_the_file_says_and_both_ends_can_end_it() {
    let port = far(|mut stream| {
        let mut all = Vec::new();
        stream.read_to_end(&mut all).unwrap();
        all.reverse();
        stream.write_all(&all).unwrap();
    });
    let running = tcp(port).start();
    let mut page = Page::new(&running, None);
    assert_eq!(page.hello["kinds"], json!(["tcp"]));
    // By its name and by its address, with bytes that do not wait for the connection, and more of them than the first credit.
    for (id, what) in [(1, json!({ "kind": "tcp", "name": "far" })), (2, json!({ "kind": "tcp", "to": format!("LOCALHOST:{port}") }))] {
        page.open(id, what);
        page.send_all(id, &(0..500_000).map(|at| (at % 251) as u8).collect::<Vec<u8>>());
        page.send(END, id, b"");
        let got = page.bytes_until(id, |got| got.len() >= 500_000);
        assert!(got.iter().rev().enumerate().all(|(at, byte)| *byte == (at % 251) as u8) && got.len() == 500_000);
        // Both sides are done, so the end of the bytes and the end of the stream may be one frame.
        assert_eq!(page.error_of(id), json!({}));
    }
    let numbers = running.sites.line().of_site(HOST).unwrap();
    assert_eq!((numbers.numbers.tcp.load(Ordering::Relaxed), numbers.counts.held("reach", &super::super::counts::Who::Site)), (2, 0));
}

#[test]
fn what_the_file_does_not_name_is_refused_without_a_reason() {
    let port = far(|_| {});
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut bed = tcp(port);
    bed.plan.tcp.extend([target("mine", port, Allowed::User), target("shut", closed, Allowed::Anyone)]);
    let running = bed.start();
    let mut page = Page::new(&running, None);
    let cases = [
        json!({ "kind": "tcp", "name": "mine" }), json!({ "kind": "tcp", "name": "other" }), json!({ "kind": "tcp", "to": "127.0.0.1:22" }), json!({ "kind": "tcp", "to": "169.254.169.254:80" }), json!({ "kind": "tcp", "to": format!("127.0.0.1:{port}") }),
        json!({ "kind": "tcp" }), json!({ "kind": "tcp", "name": "far", "to": format!("localhost:{port}") }), json!({ "kind": "udp", "name": "far" }), json!({ "kind": "sql" }), json!({ "kind": "call", "name": "x" }), json!({ "kind": "mail" }),
    ];
    let mut id = 0;
    for what in cases {
        id += 1;
        page.open(id, what.clone());
        assert_eq!(page.error_of(id), json!({ "error": "AZ_DENIED", "message": "this site does not allow it to this page" }), "{what}");
    }
    for what in [json!({ "kind": "exec", "name": "x" }), json!({ "kind": "tcp", "name": "far", "port": "22" }), json!({ "kind": "tcp", "name": 5 }), json!([]), json!({})] {
        id += 1;
        page.open(id, what.clone());
        assert_eq!(page.error_of(id)["error"], "AZ_BAD_REQUEST", "{what}");
    }
    page.open(id + 1, json!({ "kind": "tcp", "name": "shut" }));
    assert_eq!(page.error_of(id + 1)["error"], "AZ_AWAY");
    assert_eq!(running.sites.line().of_site(HOST).unwrap().numbers.refused.load(Ordering::Relaxed), u64::from(id + 1));
    // The way out judges by itself: the same entry, with the rules that are used outside of a test.
    let running = Bed { allowed: super::super::reach::is_public, ..tcp(port) }.start();
    let mut page = Page::new(&running, None);
    page.open(1, json!({ "kind": "tcp", "name": "far" }));
    assert_eq!(page.error_of(1)["error"], "AZ_DENIED");
}

#[test]
fn connections_are_counted_at_the_same_moment_and_over_time_and_their_bytes_too() {
    let port = far(|mut stream| {
        let _ = io::copy(&mut stream.try_clone().unwrap(), &mut stream);
    });
    let most = |most: Most| Bed { most, ..tcp(port) }.start();
    let what = json!({ "kind": "tcp", "name": "far" });
    let running = most(Most { reach: (1, 2, 100), ..Most::default() });
    let mut page = Page::new(&running, None);
    for id in 1..=3 {
        page.open(id, what.clone());
    }
    assert_eq!(page.error_of(3)["error"], "AZ_LIMIT");
    page.send(CLOSE, 1, b"");
    until("a place is free", || running.sites.line().of_site(HOST).unwrap().counts.held("reach", &super::super::counts::Who::Site) == 1);
    page.open(4, what.clone());
    assert_eq!(page.of(4), (OPENED, b"{}".to_vec()));
    let running = most(Most { reaches: Rates { address: 5, ..Most::default().reaches }, ..Most::default() });
    let mut page = Page::new(&running, None);
    for id in 1..=5 {
        page.open(id, what.clone());
        page.send(CLOSE, id, b"");
    }
    page.open(6, what.clone());
    let why = page.error_of(6);
    assert!(why["error"] == "AZ_LIMIT" && (1..=72).contains(&why["retry_after"].as_u64().unwrap()), "{why}");
    // An echo counts twice.
    let running = most(Most { reach_bytes: Rates { address: 100_000, ..Most::default().reach_bytes }, ..Most::default() });
    let mut page = Page::new(&running, None);
    page.open(1, what.clone());
    page.send(DATA, 1, &[7; 60_000]);
    assert_eq!(page.error_of(1)["error"], "AZ_LIMIT");
    page.open(2, what);
    assert_eq!(page.error_of(2)["error"], "AZ_LIMIT");
}

#[test]
fn a_far_side_that_breaks_or_says_nothing_ends_the_stream() {
    let port = far(|mut stream| {
        stream.write_all(b"hello").unwrap();
        let mut one = [0];
        let _ = stream.read(&mut one);
        if one == *b"q" {
            thread::sleep(seconds(30));
        }
    });
    let running = Bed { most: Most { times: Times { quiet: seconds(2), ..times() }, ..Most::default() }, ..tcp(port) }.start();
    let mut page = Page::new(&running, None);
    page.open(1, json!({ "kind": "tcp", "name": "far" }));
    assert_eq!(page.bytes_until(1, |got| got.len() >= 5), b"hello");
    page.send(DATA, 1, b"x");
    assert_eq!(page.of(1), (END, vec![]), "the far side has ended");
    page.send(END, 1, b"");
    assert_eq!(page.of(1), (CLOSE, vec![]));
    page.open(2, json!({ "kind": "tcp", "name": "far" }));
    page.send(DATA, 2, b"q");
    assert_eq!(page.error_of(2)["error"], "AZ_TIMEOUT");
}

#[test]
fn datagrams_stay_whole() {
    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    thread::spawn({
        let stop = Arc::clone(&stop);
        move || {
            let mut buffer = [0u8; 4_000];
            while !stop.load(Ordering::SeqCst) {
                let Ok((count, from)) = server.recv_from(&mut buffer) else { return };
                buffer[..count].reverse();
                server.send_to(&buffer[..count], from).unwrap();
                // One that is too long for the page, which is lost.
                server.send_to(&[0; 3_000], from).unwrap();
            }
        }
    });
    let running = Bed { plan: Plan { udp: vec![target("time", port, Allowed::Anyone)], ..Plan::default() }, allowed: anywhere, database: false, ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    page.open(1, json!({ "kind": "udp", "name": "time" }));
    for size in [1usize, 1_400, 700] {
        page.send(DATA, 1, &(0..size).map(|at| at as u8).collect::<Vec<_>>());
        let got = loop {
            if let (DATA, bytes) = page.of(1) {
                break bytes;
            }
        };
        assert_eq!(got, (0..size).map(|at| at as u8).rev().collect::<Vec<_>>());
    }
    page.send(DATA, 1, &[0; 1_401]);
    assert_eq!(page.error_of(1)["error"], "AZ_TOO_LARGE");
    // Nobody listens: datagrams are lost, and nothing breaks.
    stop.store(true, Ordering::SeqCst);
}

#[test]
fn a_call_gives_the_bytes_and_the_visitor_to_the_functions() {
    let functions: super::super::Functions = Arc::new(|root, name, input, visitor, until| match name {
        "echo" => Ok(json!({ "root": root.is_some(), "input": String::from_utf8_lossy(input), "signed_in": visitor.signed_in, "id": format!("{:?}", visitor.claims.get("user.id")), "soon": until > Instant::now() }).to_string().into_bytes()),
        "large" => Ok(vec![b' '; 300_000]),
        "slow" => {
            thread::sleep(seconds(5));
            Ok(b"{}".to_vec())
        }
        "panic" => panic!("on purpose, in a test"),
        _ => Err(Refusal::new("AZ_DENIED", "there is no such function for you")),
    });
    let running = Bed { functions: Some(functions), database: false, most: Most { work: (2, 2, 2), ..Most::default() }, ..Bed::default() }.start();
    running.sign_in("ann", person("ann", 7));
    let mut page = Page::new(&running, Some("ann"));
    let call = |page: &mut Page, id: u32, name: &str, input: &[&[u8]]| {
        page.open(id, json!({ "kind": "call", "name": name }));
        input.iter().for_each(|piece| page.send(DATA, id, piece));
        page.send(END, id, b"");
    };
    call(&mut page, 1, "echo", &[b"{\"a\":", b"5}"]);
    let got = page.bytes_until(1, |got| serde_json::from_slice::<Value>(got).is_ok());
    assert_eq!(serde_json::from_slice::<Value>(&got).unwrap(), json!({ "root": false, "input": "{\"a\":5}", "signed_in": true, "id": "Some(Int(7))", "soon": true }));
    assert_eq!(page.of(1), (CLOSE, vec![]));
    call(&mut page, 2, "large", &[]);
    assert_eq!(page.bytes_until(2, |got| got.len() >= 300_000).len(), 300_000);
    call(&mut page, 3, "other", &[]);
    assert_eq!(page.error_of(3)["error"], "AZ_DENIED");
    call(&mut page, 4, "panic", &[]);
    assert_eq!(page.error_of(4)["error"], "AZ_FN_FAILED", "the page is told, and nothing else ends");
    // Two at the same moment, and the third is told to wait.
    for id in 5..=7 {
        call(&mut page, id, "slow", &[]);
    }
    assert_eq!(page.error_of(7)["error"], "AZ_BUSY");
    assert_eq!(page.bytes_until(5, |got| got == b"{}"), b"{}");
    // An input over the cap.
    page.open(8, json!({ "kind": "call", "name": "echo" }));
    page.send_all(8, &vec![b' '; MOST_INPUT + 1]);
    assert_eq!(page.error_of(8)["error"], "AZ_TOO_LARGE");
}

#[test]
fn a_mail_goes_to_a_receiver_of_the_file_and_so_many_do() {
    let running = Bed { plan: Plan { mail: Some(mail_rules(2, 6)), ..Plan::default() }, database: false, ..Bed::default() }.start();
    for name in ["ann", "bob", "cem", "dee"] {
        running.sign_in(name, person(name, 1));
    }
    running.sign_in("ann2", VisitorClaims { token: b"other.1".to_vec(), ..person("ann", 1) });
    let send = |page: &mut Page, id: u32, to: &str| {
        page.open(id, json!({ "kind": "mail" }));
        page.send(DATA, id, json!({ "to": to, "subject": "hi", "text": "x" }).to_string().as_bytes());
        page.send(END, id, b"");
        page.error_of(id)["error"].as_str().unwrap_or("").to_string()
    };
    let mut ann = Page::new(&running, Some("ann"));
    assert_eq!(ann.hello["kinds"], json!(["mail"]));
    assert_eq!(send(&mut ann, 1, "victim@example.com"), "AZ_DENIED");
    assert_eq!((send(&mut ann, 2, "self"), send(&mut ann, 3, "office@blog.example")), (String::new(), String::new()));
    assert_eq!(send(&mut ann, 4, "self"), "AZ_LIMIT", "two in an hour");
    // The same person with another sign-in: the receiver has had one, so one more goes out and then no more.
    let mut again = Page::new(&running, Some("ann2"));
    assert_eq!((send(&mut again, 1, "self"), send(&mut again, 2, "self")), (String::new(), "AZ_LIMIT".into()));
    // A flood that is refused by its own limit uses up nothing of the receiver, else a stranger could shut the form of a site.
    let mut flood = Page::new(&running, None);
    let answers: Vec<String> = (1..=20).map(|id| send(&mut flood, id, "nobody@example.com")).chain((21..=40).map(|id| send(&mut ann, id, "office@blog.example"))).collect();
    assert!(answers.iter().all(|answer| answer == "AZ_DENIED" || answer == "AZ_LIMIT"));
    let mut anonymous = Page::new(&running, None);
    assert_eq!(send(&mut anonymous, 1, "self"), "AZ_DENIED");
    for (name, wanted) in [("bob", ["", ""]), ("cem", ["", "AZ_LIMIT"]), ("dee", ["AZ_LIMIT", "AZ_LIMIT"])] {
        let mut page = Page::new(&running, Some(name));
        assert_eq!([send(&mut page, 1, "office@blog.example"), send(&mut page, 2, "office@blog.example")], wanted, "{name}: the site has six a day");
    }
    let mails = running.mails.lock().unwrap().clone();
    assert_eq!(mails.iter().map(|(to, _)| to.as_str()).collect::<Vec<_>>(), ["ann@mail.example", "office@blog.example", "ann@mail.example", "office@blog.example", "office@blog.example", "office@blog.example"]);
    assert!(mails.iter().all(|(to, text)| text.contains(&format!("\r\nTo: <{to}>\r\n")) && text.contains("From: <blog@blog.example>\r\n")));
}

#[test]
fn a_mail_server_that_refuses_is_not_quoted_to_a_visitor() {
    let running = Bed { plan: Plan { mail: Some(mail_rules(5, 5)), ..Plan::default() }, database: false, ..Bed::default() }.start();
    running.mail_works.store(false, Ordering::SeqCst);
    let mut page = Page::new(&running, None);
    page.open(1, json!({ "kind": "mail" }));
    page.send(DATA, 1, br#"{"to":"office@blog.example","text":"x"}"#);
    page.send(END, 1, b"");
    let why = page.error_of(1);
    assert!(why["error"] == "AZ_AWAY" && !why.to_string().contains("550"), "{why}");
}

#[test]
fn a_broken_frame_ends_the_socket_with_its_code() {
    let running = Bed::default().start();
    let cases: [(&str, fn(&mut Page), u16); 8] = [
        ("a text", |page| page.raw(0x81, b"hi"), 1003),
        ("a reserved bit", |page| page.raw(0xC2, b"hello"), 1002),
        ("a short frame", |page| page.raw(0x82, b"abc"), 1002),
        ("a stream that never was", |page| page.send(DATA, 5, b"x"), 1002),
        ("a message over the cap", |page| page.raw(0x82, &[3; 70_000]), 1009),
        ("no mask", |page| page.stream.write_all(&[0x82, 0x01, 0x00]).unwrap(), 1002),
        ("parts without end", |page| {
            page.raw(0x02, b"\x03");
            (0..300).for_each(|_| page.raw(0x00, b""));
        }, 1008),
        ("a goodbye", |page| page.raw(0x88, &[0x03, 0xE9]), 1001),
    ];
    for (what, act, code) in cases {
        let mut page = Page::new(&running, None);
        act(&mut page);
        assert!(matches!(page.end(), Got::Closed(got, _) if got == code), "{what}");
        assert_eq!(page.end(), Got::Gone, "{what}: the connection is over");
    }
    until("all gone", || running.sites.line().sockets() == 0);
}

/// The far side takes nothing: what the page may send is bounded, whatever the page thinks of it.
#[test]
fn bytes_beyond_the_credit_end_the_socket() {
    let port = far(|stream| {
        thread::sleep(seconds(30));
        drop(stream);
    });
    let running = tcp(port).start();
    let mut page = Page::new(&running, None);
    page.open(1, json!({ "kind": "tcp", "name": "far" }));
    let piece = [&[0x82, 0xFF, 0, 0, 0, 0, 0, 1, 0, 5, 0, 0, 0, 0, DATA, 0, 0, 0, 1][..], &[7; 65_536]].concat();
    // 128 MB: far more than the buffers of the system between the proxy and the far side.
    let _ = (0..2_000).take_while(|_| page.stream.write_all(&piece).is_ok()).count();
    until("the socket is gone", || running.sites.line().sockets() == 0);
    assert!(running.sites.line().held() < 100_000);
}

#[test]
fn half_a_frame_and_a_silent_client_do_not_stay() {
    let quick = Times { frame: seconds(1), ping: seconds(2), pong: seconds(1), ..times() };
    let running = Bed { most: Most { times: quick, ..Most::default() }, ..Bed::default() }.start();
    let mut half = Page::new(&running, None);
    half.stream.write_all(&[0x82, 0xFE, 0xFF]).unwrap();
    assert!(matches!(half.end(), Got::Closed(1008, _)));
    // One that answers the ping stays, one that does not goes: a cable that was pulled out says nothing.
    let (mut alive, silent) = (Page::new(&running, None), Page::new(&running, None));
    for _ in 0..3 {
        assert_eq!(alive.next(), Got::Ping);
        alive.raw(0x8A, b"");
    }
    until("the silent one is gone", || running.sites.line().sockets() == 1);
    drop(silent);
    alive.raw(0x89, b"are you there");
    assert_eq!(alive.next(), Got::Pong(b"are you there".to_vec()));
}

/// The look at the sockets comes late here, as on a computer that stood still: whoever was not asked yet is asked, and not dropped.
#[test]
fn nobody_is_dropped_for_an_answer_before_he_was_asked() {
    let quick = Times { ping: seconds(1), pong: Duration::from_millis(1), ..times() };
    let running = Bed { most: Most { times: quick, ..Most::default() }, ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    assert_eq!(page.next(), Got::Ping);
    assert_eq!(page.next(), Got::Gone);
}

#[test]
fn a_socket_that_nobody_needs_is_closed() {
    let running = Bed { most: Most { times: Times { idle: seconds(2), ..times() }, ..Most::default() }, ..Bed::default() }.start();
    let (mut idle, mut used) = (Page::new(&running, None), Page::new(&running, None));
    drop(Sql::open(&mut used, 1));
    assert_eq!(idle.end(), Got::Closed(4408, "AZ_IDLE".into()));
    assert!(Sql::again(&mut used, 1).query("SELECT 1").is_ok(), "one with a stream stays");
}

#[test]
fn a_socket_has_so_many_streams_and_a_visitor_opens_so_many() {
    let running = Bed::default().start();
    let mut page = Page::new(&running, None);
    for id in 1..=MOST_STREAMS as u32 {
        page.open(id, json!({ "kind": "sql" }));
        assert_eq!(page.of(id).0, OPENED);
    }
    page.open(100, json!({ "kind": "sql" }));
    assert_eq!(page.error_of(100)["error"], "AZ_LIMIT");
    page.send(CLOSE, 3, b"");
    page.open(101, json!({ "kind": "sql" }));
    assert_eq!(page.of(101).0, OPENED);
    let running = Bed { most: Most { opens: Rates { address: 10, ..Most::default().opens }, ..Most::default() }, ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    for id in 1..=10 {
        page.open(id, json!({ "kind": "sql" }));
        page.send(CLOSE, id, b"");
    }
    page.open(11, json!({ "kind": "sql" }));
    assert_eq!(page.error_of(11)["error"], "AZ_LIMIT");
}

/// Streams in every state in which something waits for somebody else: none of them keeps the thread busy.
#[test]
fn a_line_on_which_nothing_happens_costs_nothing() {
    let port = far(|mut stream| {
        stream.write_all(&[7; 200_000]).unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        thread::sleep(seconds(30));
    });
    let nobody = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let functions: super::super::Functions = Arc::new(|_, _, _, _, _| {
        thread::sleep(seconds(5));
        Ok(b"{}".to_vec())
    });
    let mut bed = tcp(port);
    bed.plan.udp = vec![target("nobody", nobody, Allowed::Anyone)];
    let running = Bed { functions: Some(functions), ..bed }.start();
    let mut page = Page::new(&running, None);
    page.gives_credit = false;
    // The far side has ended and its bytes wait for credit; the far side has ended and all of them are read; nobody listens; a call runs.
    page.open(1, json!({ "kind": "tcp", "name": "far" }));
    page.open(2, json!({ "kind": "tcp", "name": "far" }));
    page.send(WINDOW, 2, &400_000u32.to_be_bytes());
    page.open(3, json!({ "kind": "udp", "name": "nobody" }));
    page.send(DATA, 3, b"x");
    page.open(4, json!({ "kind": "call", "name": "slow" }));
    page.send(END, 4, b"");
    let (mut waits, mut whole, mut ended) = (0, 0, false);
    while waits < 65_536 || whole < 200_000 || !ended {
        match page.next() {
            Got::Frame { kind: DATA, id: 1, body } => waits += body.len(),
            Got::Frame { kind: DATA, id: 2, body } => whole += body.len(),
            Got::Frame { kind: END, id: 2, .. } => ended = true,
            Got::Frame { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    thread::sleep(Duration::from_millis(300));
    let before = running.sites.line().turns();
    thread::sleep(seconds(2));
    let turns = running.sites.line().turns() - before;
    assert!(turns <= 5, "{turns} turns in two quiet seconds");
}

/// Statements of one socket wait for each other instead of running into the limit of the gate, and all are answered.
#[test]
fn many_streams_at_once_are_all_answered() {
    static NOW: AtomicUsize = AtomicUsize::new(0);
    static MOST: AtomicUsize = AtomicUsize::new(0);
    let answer = |_: &str, args: &[BindValue]| {
        MOST.fetch_max(NOW.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(20));
        NOW.fetch_sub(1, Ordering::SeqCst);
        Ok(rows(&["a"], vec![args.to_vec()]))
    };
    let running = Bed { answer: Box::new(answer), ..Bed::default() }.start();
    let mut page = Page::new(&running, None);
    for id in 1..=20 {
        drop(Sql::open(&mut page, id));
    }
    for id in 1..=20u32 {
        Sql::again(&mut page, id).ask(&format!("CALL az_{}('answer {id}')", handle(0)));
    }
    let mut answered = std::collections::BTreeSet::new();
    let mut texts: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    while answered.len() < 20 {
        if let Got::Frame { kind: DATA, id, body } = page.next() {
            let text = texts.entry(id).or_default();
            text.extend(body);
            if String::from_utf8_lossy(text).contains(&format!("answer {id}")) {
                answered.insert(id);
            }
        }
    }
    assert!((2..=MOST_STATEMENTS).contains(&MOST.load(Ordering::SeqCst)));
}

/// A listener has far fewer places than these sockets: they left it, and their threads with it.
#[test]
fn quiet_sockets_leave_the_listener() {
    let running = Bed { most: Most { sockets_of_address: 300, connects: Rates { address: 10_000, ..Most::default().connects }, ..Most::default() }, ..Bed::default() }.start();
    let mut pages: Vec<Page> = (0..300).map(|_| Page::new(&running, None)).collect();
    assert_eq!(running.sites.line().sockets(), 300);
    // Each of them still answers.
    for page in &mut pages {
        page.raw(0x89, b"x");
        assert_eq!(page.next(), Got::Pong(b"x".to_vec()));
    }
    drop(pages);
    until("all gone", || running.sites.line().sockets() == 0);
    assert!(running.sites.line().held() < 100_000);
}
