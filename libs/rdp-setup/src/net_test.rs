use std::{net::TcpListener, thread};

use zeroize::Zeroizing;

use super::*;
use crate::server_test::{Machine, Plan, Silent, PASSWORD, USER};

#[test]
fn a_server_is_read_as_a_person_writes_it() {
    let good = [
        ("198.51.100.7", "198.51.100.7", 3389), (" 198.51.100.7:3390 ", "198.51.100.7", 3390), ("Server.Example", "server.example", 3389), ("server.example.:3390", "server.example", 3390),
        ("win-1", "win-1", 3389), ("2001:db8::7", "2001:db8::7", 3389), ("[2001:db8::7]:3390", "2001:db8::7", 3390),
    ];
    for (text, host, port) in good {
        let server = Server::read(text).unwrap_or_else(|| panic!("{text}"));
        assert_eq!((server.host.as_str(), server.port), (host, port));
        assert_eq!(Server::read(&server.to_string()), Some(server));
    }
    for text in ["", " ", "1.2.3", "1.2.3.4.5", "300.1.1.1", "server.example:0", "server.example:99999", "server.example:x", "a b", "-x", "x-", "a..b", "user@host", "http://x", "[::1]:0", "\u{e4}.example", &"a".repeat(64)] {
        assert_eq!(Server::read(text), None, "{text:?}");
    }
}

/// The server of the tests behind a real connection of this computer. It takes `connections` one after the other.
fn listen(plans: Vec<Plan>) -> (Server, Vec<[u8; 32]>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server { host: "127.0.0.1".to_string(), port: listener.local_addr().unwrap().port() };
    let machines: Vec<Machine> = plans.into_iter().map(Machine::new).collect();
    let hashes = machines.iter().map(|machine| machine.certificate.hash()).collect();
    let thread = thread::spawn(move || {
        for mut machine in machines {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let mut buffer = [0; 16384];
            while let Ok(count @ 1..) = stream.read(&mut buffer) {
                machine.feed(&buffer[..count]);
                if stream.write_all(&machine.take()).is_err() || machine.is_over {
                    break;
                }
            }
        }
    });
    (server, hashes, thread)
}

fn account() -> Account {
    Account { user: USER.to_string(), domain: None, password: Zeroizing::new(PASSWORD.to_string()) }
}

#[test]
fn a_look_over_the_network() {
    let (server, hashes, thread) = listen(vec![Plan::default()]);
    let end = look(&server, &Limits::default(), &Cancel::default());
    let End::Looked(look) = end else { panic!("{end:?}") };
    assert_eq!(look.certificate.hash(), hashes[0]);
    thread.join().unwrap();
}

#[test]
fn a_whole_run_over_the_network() {
    let (server, hashes, thread) = listen(vec![Plan::default()]);
    let limits = Limits { settle: Duration::from_millis(50), ..Limits::default() };
    let mut events = Vec::new();
    let end = run(&server, hashes[0], account(), Job::new("Get-Date", None, 60).unwrap(), &limits, &Cancel::default(), |event| events.push(event));
    assert_eq!(end, End::Ran(0));
    assert_eq!(events.last(), Some(&Event::Said("hello".to_string())));
    thread.join().unwrap();
}

#[test]
fn a_silent_server_and_a_stop() {
    let (server, _, thread) = listen(vec![Plan { silent: Silent::AtOnce, ..Plan::default() }, Plan { silent: Silent::AtOnce, ..Plan::default() }]);
    let limits = Limits { sign_in: Duration::from_millis(300), ..Limits::default() };
    assert_eq!(look(&server, &limits, &Cancel::default()), stopped(At::Greeting, Why::NoAnswer));
    let cancel = Cancel::default();
    let button = cancel.clone();
    let person = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        button.stop();
    });
    let before = Instant::now();
    assert_eq!(look(&server, &Limits::default(), &cancel), stopped(At::Greeting, Why::Cancelled));
    assert!(before.elapsed() < Duration::from_secs(5));
    person.join().unwrap();
    thread.join().unwrap();
}

#[test]
fn an_address_where_nobody_listens() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let end = look(&Server { host: "127.0.0.1".to_string(), port }, &Limits::default(), &Cancel::default());
    assert_eq!(end, stopped(At::Greeting, Why::Connect(ErrorKind::ConnectionRefused)));
}
