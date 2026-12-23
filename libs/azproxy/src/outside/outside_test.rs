use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::{
    smtp::tests::{Mood, Server},
    *,
};
use crate::visitor::mail::Step;

const HOST: &str = "blog.example.org";

fn ask(stream: &mut UnixStream, reader: &mut BufReader<UnixStream>, line: &str) -> String {
    stream.write_all(format!("{line}\r\n").as_bytes()).unwrap();
    hear(reader)
}

fn hear(reader: &mut BufReader<UnixStream>) -> String {
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line.as_bytes().get(3) != Some(&b'-') {
            return line;
        }
    }
}

#[test]
fn a_password_belongs_to_one_version_of_one_site_at_one_door() {
    let key = "0123456789abcdef";
    let password = password_of(key, "mail", HOST, 7);
    assert_eq!(version_of(key, "mail", HOST, "v7", &password), Some(7));
    for (door, host, user) in [("mail", HOST, "v8"), ("mail", HOST, "7"), ("mail", HOST, "v07"), ("mail", HOST, "v+7"), ("mail", "shop.example.org", "v7"), ("hosts", HOST, "v7")] {
        assert_eq!(version_of(key, door, host, user, &password), None, "{door} {host} {user}");
    }
    assert_eq!(version_of("another key", "mail", HOST, "v7", &password), None);
    assert_eq!(version_of(key, "mail", HOST, "v7", ""), None);
}

#[test]
fn the_way_out_is_the_same_after_a_start_and_another_for_another_version() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let one = link(&store, HOST, 1, &[]).unwrap();
    assert_eq!(one, link(&store, HOST, 1, &[]).unwrap(), "an app that runs goes on when the proxy starts again");
    let two = link(&store, HOST, 2, &[]).unwrap();
    assert!(one.mail.password != two.mail.password && one.id() != two.id() && one.mail.socket == two.mail.socket);
    let key = made_secret(store.proxy_root(), HOST, KEY).unwrap();
    assert!(!one.mail.password.contains(key.as_str()));
    // The key and the login of the mail server are for no app, whatever its file asks for.
    for name in [KEY, "AZL_MAIL", "azl_mail"] {
        assert!(app::secrets_of(store.proxy_root(), HOST, &[name.to_string()], None, None).is_err(), "{name}");
    }
}

/// The whole way: the door of the store, the settings in their file, a mail server, the log.
#[test]
fn a_mail_goes_from_the_door_to_the_server_and_leaves_one_line_without_an_address() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let key = made_secret(store.proxy_root(), HOST, KEY).unwrap();
    let service = Service { host: HOST.to_string(), key, ..Service::default() };
    let door = service.open_mail(&store, None).unwrap();
    let way = link(&store, HOST, 4, &[]).unwrap().mail;
    assert_eq!(way.socket, door.socket());
    let mut stream = UnixStream::connect(&way.socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert!(hear(&mut reader).ends_with("azl-mail=not-set-up\r\n"));
    let login = azlin_sdt::text::base64_std(format!("\0{}\0{}", way.user, way.password).as_bytes());
    assert!(ask(&mut stream, &mut reader, &format!("AUTH PLAIN {login}")).starts_with("535 "), "the version is not on the site");
    service.versions.write().unwrap().insert(4, Version::default());
    assert!(ask(&mut stream, &mut reader, &format!("AUTH PLAIN {login}")).starts_with("235 "));
    assert!(ask(&mut stream, &mut reader, "MAIL FROM:<a@b.example>").starts_with("554 5.3.5 "));
    // The owner sets the server: the next mail goes out, on the same connection.
    let server = Server::new(Mood::NoSuchUser);
    settings::keep(store.proxy_root(), HOST, &server.settings()).unwrap();
    assert!(ask(&mut stream, &mut reader, "MAIL FROM:<a@b.example>").starts_with("250 "));
    assert!(ask(&mut stream, &mut reader, "RCPT TO:<anna@example.net>").starts_with("250 "));
    assert!(ask(&mut stream, &mut reader, "DATA").starts_with("354 "));
    assert!(ask(&mut stream, &mut reader, "Subject: x\r\n\r\nhello\r\n.").starts_with("250 "));
    assert!(ask(&mut stream, &mut reader, "MAIL FROM:<a@b.example>").starts_with("250 "));
    assert!(ask(&mut stream, &mut reader, "RCPT TO:<anna@refused.example.org>").starts_with("550 "));
    assert!(ask(&mut stream, &mut reader, "RSET").starts_with("250 "));
    let last = crate::relay::audit::newest(&store.mail_log_file(), 10).unwrap();
    let said: Vec<(&str, &str, u64)> = last.iter().rev().map(|line| (line.kind.as_str(), line.stmt.as_str(), line.count)).collect();
    assert_eq!(said, [("not-set-up", "", 0), ("sent", "example.net", 1), ("refused-by-server", "", 0)]);
    assert!(last.iter().all(|line| !line.reason.contains('@') && !line.stmt.contains('@')), "{last:?}");
    drop(door);
    assert!(UnixStream::connect(&way.socket).is_err(), "the door is closed");
    // The hour goes on after a new start: one recipient got a mail.
    let at = last[0].ts;
    assert_eq!((sent_lately(&store, at), sent_lately(&store, at + 3_600)), (1, 0));
}

/// The app of a version reaches the hosts of its own list and no other, and the owner sees both.
#[test]
fn a_version_reaches_its_own_hosts_and_a_refused_one_is_written_down_once() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    assert!(link(&store, HOST, 1, &[]).unwrap().hosts.is_none(), "a version without a list has no such door");
    let names = ["localhost".to_string()];
    let way = link(&store, HOST, 4, &names).unwrap().hosts.unwrap();
    assert_eq!((way.names.as_slice(), way.door.password == link(&store, HOST, 4, &names).unwrap().mail.password), (&names[..], false));
    let key = made_secret(store.proxy_root(), HOST, KEY).unwrap();
    let mut service = Service { host: HOST.to_string(), key, ..Service::default() };
    service.versions.write().unwrap().extend([(4, Version { last: 1, hosts: names.to_vec() }), (5, Version::default())]);
    service.note(&store, &mut |line| panic!("{line}"));
    let _door = service.open_hosts(&store, None).unwrap();
    let ask = |version: u64, target: &str| {
        let door = link(&store, HOST, version, &names).unwrap().hosts.unwrap().door;
        let login = azlin_sdt::text::base64_std(format!("{}:{}", door.user, door.password).as_bytes());
        let mut stream = UnixStream::connect(&door.socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(format!("CONNECT {target} HTTP/1.1\r\nProxy-Authorization: Basic {login}\r\n\r\n").as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line
    };
    // A name of the list that leads to this computer, another name, a version whose list does not have it, and one that is not on the site.
    for (version, target) in [(4, "localhost:443"), (4, "example.org:443"), (4, "example.org:443"), (5, "localhost:443"), (4, "localhost:25")] {
        assert_eq!(ask(version, target), "HTTP/1.1 403 Forbidden\r\n", "{version} {target}");
    }
    assert_eq!(ask(6, "localhost:443"), "HTTP/1.1 407 Proxy Authentication Required\r\n");
    let last = crate::relay::audit::newest(&store.hosts_log_file(), 10).unwrap();
    let said: Vec<(&str, &str)> = last.iter().rev().map(|line| (line.stmt.as_str(), line.kind.as_str())).collect();
    assert_eq!(said, [("localhost", "not-public"), ("example.org", "not-listed"), ("localhost", "not-listed"), ("localhost", "port")]);
    let written: serde_json::Value = serde_json::from_slice(&std::fs::read(store.hosts_file()).unwrap()).unwrap();
    assert_eq!(written, serde_json::json!([{ "version": 4, "hosts": ["localhost"] }]));
}

#[test]
fn an_app_that_asks_for_ever_new_hosts_fills_no_log() {
    let mut lately = Lately::default();
    let mut new = |name: u64, now: u64| lately.is_new(&hosts::Refused { version: 1, host: format!("h{name}.example.org"), no: hosts::No::NotListed }, now);
    let now = 1_800_000_000;
    assert_eq!((0..500).filter(|name| new(*name, now)).count(), MOST_REFUSED);
    assert!(!new(1, now + REFUSED_EVERY - 1) && new(1, now + REFUSED_EVERY) && !new(1, now + REFUSED_EVERY));
}

#[test]
fn a_mail_that_somebody_may_have_always_has_its_line() {
    let lines = Counts::default();
    let written = |outcome: &Outcome, count: u64| (0..count).filter(|_| is_written(&lines, outcome, 1_800_000_000_000)).count() as u64;
    assert_eq!(written(&Outcome::LimitReached(Limit::Size), LINES.most + 5), LINES.most);
    for outcome in [Outcome::Sent { answer: String::new() }, Outcome::Unknown { why: String::new() }] {
        assert_eq!(written(&outcome, 3), 3);
    }
}

#[test]
fn a_mail_server_that_is_away_is_not_waited_for_by_every_app() {
    let away = Mutex::new(None);
    let server = |port: u16| Mail { host: "mail.example.org".to_string(), port, implicit_tls: false, user: None, password: None, from: "blog@example.org".to_string() };
    let calls = std::cell::Cell::new(0);
    let gone = || {
        calls.set(calls.get() + 1);
        Err(Fault::Away { step: Step::Connect, why: "no route".to_string() })
    };
    let now = Instant::now();
    for (port, at, expected) in [(25, now, 1), (25, now, 1), (587, now, 2), (587, now + STAYS_AWAY + Duration::from_secs(5), 3)] {
        assert!(matches!(open_or_away(&away, &server(port), at, &gone), Err(Fault::Away { step: Step::Connect, .. })));
        assert_eq!(calls.get(), expected, "port {port}");
    }
}

#[test]
fn the_line_for_the_log_names_no_address_and_no_login() {
    let over = Over { version: 2, domains: vec!["example.net".to_string(), "example.com".to_string()], recipients: 3, refused: 1, outcome: Outcome::Refused(No::Server { step: Step::Text, code: 550, words: "anna@example.net is over quota".to_string() }) };
    assert_eq!(line_of(HOST, &over), "blog.example.org: mail of version 2 to 3 at example.net, example.com, 1 refused: refused-by-server: the text: the mail server answered 550 (an address) is over quota");
    let over = Over { version: 2, domains: Vec::new(), recipients: 0, refused: 0, outcome: Outcome::NotSetUp };
    assert_eq!(line_of(HOST, &over), "blog.example.org: mail of version 2 to nobody: not-set-up");
}
