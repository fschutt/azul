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
    let one = link(&store, HOST, 1).unwrap();
    assert_eq!(one, link(&store, HOST, 1).unwrap(), "an app that runs goes on when the proxy starts again");
    let two = link(&store, HOST, 2).unwrap();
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
    let way = link(&store, HOST, 4).unwrap().mail;
    assert_eq!(way.socket, door.socket());
    let mut stream = UnixStream::connect(&way.socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert!(hear(&mut reader).ends_with("azl-mail=not-set-up\r\n"));
    let login = azlin_sdt::text::base64_std(format!("\0{}\0{}", way.user, way.password).as_bytes());
    assert!(ask(&mut stream, &mut reader, &format!("AUTH PLAIN {login}")).starts_with("535 "), "the version is not on the site");
    service.versions.note(&[4], 1_800_000_000);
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
    assert_eq!((sent_lately(&store, at + 60), sent_lately(&store, at + 7_200)), (vec![(last[1].ts, 1)], Vec::new()));
}

/// A new version that does not start: the one before goes on answering, for days if nobody looks.
#[test]
fn the_version_that_answers_may_use_the_doors_for_as_long_as_it_answers() {
    let versions = Versions::default();
    versions.note(&[7], 1_000);
    versions.note(&[8], 1_000 + STAYS + 1);
    assert_eq!([0, 7, 8].map(|version| versions.is_on(version)), [false, false, true]);
    versions.answering.store(7, Ordering::Relaxed);
    assert!(versions.is_on(7), "at once, also after a new start of the proxy");
    versions.note(&[8], 100_000);
    versions.answering.store(8, Ordering::Relaxed);
    versions.note(&[8], 100_000 + STAYS);
    assert!(versions.is_on(7), "its last requests end");
    versions.note(&[8], 100_001 + STAYS);
    assert!(!versions.is_on(7) && versions.is_on(8));
}

#[test]
fn a_mail_that_somebody_may_have_always_has_its_line() {
    let lines = Counts::default();
    let written = |outcome: &Outcome, count: u64| (0..count).filter(|_| is_written(HOST, &lines, outcome, 1_800_000_000_000)).count() as u64;
    assert_eq!(written(&Outcome::LimitReached(Limit::Size), LINES.most + 5), LINES.most);
    for outcome in [Outcome::Sent { answer: String::new() }, Outcome::Unknown { why: String::new() }] {
        assert_eq!(written(&outcome, 3), 3);
    }
}

#[test]
fn a_mail_server_that_is_away_is_not_waited_for_by_every_app() {
    let away = Mutex::new(None);
    let server = |port: u16| Mail { host: "mail.example.org".to_string(), port, implicit_tls: false, user: None, password: None, from: "blog@example.org".to_string() };
    let now = Instant::now();
    assert!(away_lately(&away, &server(25), now).is_none());
    // A server that answers and refuses is there.
    let refused = Fault::Refused { step: Step::Login, code: 535, words: String::new() };
    assert!(noted::<()>(&away, &server(25), Err(refused)).is_err() && away_lately(&away, &server(25), now).is_none());
    assert!(noted::<()>(&away, &server(25), Err(Fault::Away { step: Step::Connect, why: "no route".to_string() })).is_err());
    assert!(matches!(away_lately(&away, &server(25), now), Some(Fault::Away { step: Step::Connect, why }) if why == "no route"));
    assert!(away_lately(&away, &server(587), now).is_none(), "another one is asked");
    assert!(away_lately(&away, &server(25), now + STAYS_AWAY + Duration::from_secs(5)).is_none(), "after a while it is asked again");
}

#[test]
fn the_line_for_the_log_names_no_address_and_no_login() {
    let over = Over { version: 2, domains: vec!["example.net".to_string(), "example.com".to_string()], recipients: 3, refused: 1, outcome: Outcome::Refused(No::Server { step: Step::Text, code: 550, words: "anna@example.net is over quota".to_string() }) };
    assert_eq!(line_of(HOST, &over), "blog.example.org: mail of version 2 to 3 at example.net, example.com, 1 refused: refused-by-server: the text: the mail server answered 550 (an address) is over quota");
    let over = Over { version: 2, domains: Vec::new(), recipients: 0, refused: 0, outcome: Outcome::NotSetUp };
    assert_eq!(line_of(HOST, &over), "blog.example.org: mail of version 2 to nobody: not-set-up");
}
