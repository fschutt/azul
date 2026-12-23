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
use crate::{
    fixtures::{container, keyset, open, SITE},
    visitor::mail::Step,
};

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
    let seven = Caller { version: 7, started: Stands::OnSite };
    let password = seven.password(key, "mail", HOST);
    assert_eq!(Caller::of(key, "mail", HOST, "v7", &password), Some(seven));
    // The preview of the same version has another login, and neither of them can say that it is the other.
    let preview = Caller { version: 7, started: Stands::Preview };
    assert_eq!(Caller::of(key, "mail", HOST, "p7", &preview.password(key, "mail", HOST)), Some(preview));
    assert_eq!(Caller::of(key, "mail", HOST, "v7", &preview.password(key, "mail", HOST)), None);
    for (door, host, user) in [("mail", HOST, "p7"), ("mail", HOST, "v8"), ("mail", HOST, "7"), ("mail", HOST, "v07"), ("mail", HOST, "v+7"), ("mail", HOST, "\u{e4}7"), ("mail", HOST, ""), ("mail", "shop.example.org", "v7"), ("hosts", HOST, "v7")] {
        assert_eq!(Caller::of(key, door, host, user, &password), None, "{door} {host} {user}");
    }
    assert_eq!(Caller::of("another key", "mail", HOST, "v7", &password), None);
    assert_eq!(Caller::of(key, "mail", HOST, "v7", ""), None);
}

#[test]
fn the_way_out_is_the_same_after_a_start_and_another_for_another_version() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let one = link(&store, HOST, 1, Stands::OnSite, &[]).unwrap();
    assert_eq!(one, link(&store, HOST, 1, Stands::OnSite, &[]).unwrap(), "an app that runs goes on when the proxy starts again");
    let two = link(&store, HOST, 2, Stands::OnSite, &[]).unwrap();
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
    let way = link(&store, HOST, 4, Stands::OnSite, &[]).unwrap().mail;
    assert_eq!(way.socket, door.socket());
    let mut stream = UnixStream::connect(&way.socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    assert!(hear(&mut reader).ends_with("azl-mail=not-set-up\r\n"));
    let login = azlin_sdt::text::base64_std(format!("\0{}\0{}", way.user, way.password).as_bytes());
    assert!(ask(&mut stream, &mut reader, &format!("AUTH PLAIN {login}")).starts_with("535 "), "the version is not on the site");
    service.versions.note(&[(4, Stands::OnSite, Vec::new())], crate::clock::now(), &|_| Vec::new());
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

/// The whole way of a mail of a preview: the app hears that it was taken, the mail server hears nothing, and the owner sees it.
#[test]
fn a_mail_of_a_preview_reaches_nobody_until_the_owner_wants_it() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let service = Service { host: HOST.to_string(), key: made_secret(store.proxy_root(), HOST, KEY).unwrap(), ..Service::default() };
    let server = Server::new(Mood::Good);
    settings::keep(store.proxy_root(), HOST, &server.settings()).unwrap();
    let _door = service.open_mail(&store, None).unwrap();
    let stands = |version: u64| if version == 5 { Stands::Preview } else { Stands::OnSite };
    service.versions.note(&[(4, stands(4), Vec::new()), (5, stands(5), Vec::new())], crate::clock::now(), &|_| Vec::new());
    let send = |version: u64, to: &str| {
        let way = link(&store, HOST, version, stands(version), &[]).unwrap().mail;
        let mut stream = UnixStream::connect(&way.socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        hear(&mut reader);
        let login = azlin_sdt::text::base64_std(format!("\0{}\0{}", way.user, way.password).as_bytes());
        ["235 ", "250 ", "250 ", "354 "].iter().zip([format!("AUTH PLAIN {login}"), "MAIL FROM:<shop@b.example>".to_string(), format!("RCPT TO:<{to}>"), "DATA".to_string()]).for_each(|(good, line)| assert!(ask(&mut stream, &mut reader, &line).starts_with(good), "{line}"));
        ask(&mut stream, &mut reader, "Subject: your order\r\n\r\nhello\r\n.")
    };
    assert!(send(5, "anna@example.net").starts_with("250 ") && send(5, "bob@example.com").starts_with("250 "));
    assert!(send(4, "carla@example.net").starts_with("250 "));
    let heard = server.heard(1);
    assert!(heard.len() == 1 && heard[0].contains("carla@example.net"), "only the mail of the site: {heard:?}");
    let now = crate::clock::now();
    let held: Vec<(u64, u64, String)> = held::read(&store, now).unwrap().into_iter().map(|one| (one.version, one.mails, one.to)).collect();
    assert_eq!(held, [(5, 2, "bob@example.com".to_string())]);
    let last = crate::relay::audit::newest(&store.mail_log_file(), 10).unwrap();
    assert_eq!(last.iter().rev().map(|line| (line.kind.as_str(), line.stmt.as_str())).collect::<Vec<_>>(), [("held", "example.net"), ("held", "example.com"), ("sent", "example.net")]);
    assert!(last.iter().all(|line| !line.reason.contains('@') && !line.stmt.contains('@')), "{last:?}");
    assert_eq!(sent_lately(&store, now), [(last[0].ts, 1)], "the hour of the site is for its own mails");
    // The owner wants them: the next one goes out.
    settings::keep(store.proxy_root(), HOST, &settings::MailSettings { previews: settings::Previews::Send, ..server.settings() }).unwrap();
    assert!(send(5, "dora@example.net").starts_with("250 "));
    assert!(server.heard(2).iter().any(|text| text.contains("dora@example.net")));
}

/// The process says whose mail it is, and not the place that its version has by now: a customer's order that began before the owner went back is
/// one of the site, and nothing of a preview is ever passed off as one.
#[test]
fn a_mail_belongs_to_what_its_process_was_started_as() {
    let versions = Versions::default();
    let [site, preview] = [Stands::OnSite, Stands::Preview].map(|started| Caller { version: 8, started });
    let note = |stands: Stands, now: u64| versions.note(&[(7, Stands::OnSite, Vec::new()), (8, stands, Vec::new())], now, &|_| Vec::new());
    // Nobody was shown it: neither gets in.
    assert_eq!([site, preview].map(|caller| versions.lets_in(caller, 1_000)), [false; 2]);
    note(Stands::Preview, 1_000);
    assert_eq!([site, preview].map(|caller| versions.lets_in(caller, 1_000)), [false, true], "it was never on the site");
    assert_eq!(versions.whose(preview, 1_000), Whose::Preview);
    // It goes live. Until its process has started again nobody knows who sends: nothing goes out, and nothing is called taken.
    versions.answering.store(8, Ordering::Relaxed);
    assert_eq!([site, preview].map(|caller| versions.whose(caller, 1_001)), [Whose::Site, Whose::NotKnown], "at once, without a look");
    note(Stands::OnSite, 1_001);
    // The owner goes back, and a link of 8 is open: the last orders of its process are the ones of customers.
    versions.answering.store(7, Ordering::Relaxed);
    note(Stands::Preview, 1_002);
    assert_eq!([site, preview].map(|caller| (versions.lets_in(caller, 1_002), versions.whose(caller, 1_002))), [(true, Whose::Site), (true, Whose::NotKnown)]);
    note(Stands::Preview, 1_002 + SETTLES);
    assert_eq!([1_002 + SETTLES, 1_003 + SETTLES].map(|now| versions.whose(preview, now)), [Whose::NotKnown, Whose::Preview]);
    // An hour later the login of the site is good for nothing, also when the app kept it.
    note(Stands::Preview, 1_002 + STAYS);
    assert_eq!([1_002 + STAYS, 1_003 + STAYS].map(|now| [site, preview].map(|caller| versions.lets_in(caller, now))), [[true, true], [false, true]]);
}

/// Two looks of the loop are up to a day apart (`poll-seconds`): the version of a share has its customers all that time, and one that left the
/// site between them has its last requests. The time counts from the look that finds it gone.
#[test]
fn a_version_on_the_site_keeps_its_doors_however_long_the_next_look_takes() {
    const DAY: u64 = 86_400;
    let versions = Versions::default();
    let site = Caller { version: 8, started: Stands::OnSite };
    let note = |stands: Option<Stands>, now: u64| versions.note(&std::iter::once((7, Stands::OnSite, Vec::new())).chain(stands.map(|stands| (8, stands, Vec::new()))).collect::<Vec<_>>(), now, &|_| Vec::new());
    note(Some(Stands::OnSite), 1_000);
    assert_eq!((versions.lets_in(site, 1_000 + DAY), versions.whose(site, 1_000 + DAY)), (true, Whose::Site));
    note(None, 1_000 + DAY);
    assert!(versions.lets_in(site, 1_000 + DAY + STAYS), "its last requests end");
    note(None, 1_001 + DAY + STAYS);
    assert!(!versions.lets_in(site, 1_001 + DAY + STAYS) && matches!(versions.listed(8, "h.example.org"), Listed::OldVersion));
}

/// A share begins between two looks: what the visitors are shown says it, and not the last look. When its process was never started again (the
/// key of the doors could not be read), the mails of who tries it later are none of the site.
#[test]
fn what_the_visitors_are_shown_counts_before_the_last_look() {
    let dir = TempDir::new("outside");
    let site = |number: u64| {
        let keys = keyset();
        let folder = dir.path().join(number.to_string());
        crate::fixtures::decode(&open(container(&keys, SITE, number, &[("index.html", b"x")]).0, &keys), &folder).unwrap();
        Arc::new(Site::load(&folder).unwrap())
    };
    let (seven, eight) = (site(7), site(8));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&seven));
    let versions = Versions { on_show: shared.on_show(), ..Versions::default() };
    let [of_site, of_preview] = [Stands::OnSite, Stands::Preview].map(|started| Caller { version: 8, started });
    let link = crate::rollout::Preview { token: crate::plan::token_hash(HOST, "tok1"), until: u64::MAX, site: Arc::clone(&eight), of_key: false };
    let show = |split: Option<crate::rollout::Split>| shared.set_picture(crate::rollout::Picture { host: HOST.to_string(), split, previews: vec![link.clone()], ..crate::rollout::Picture::default() });
    show(None);
    versions.note(&[(7, Stands::OnSite, Vec::new()), (8, Stands::Preview, Vec::new())], 1_000, &|_| Vec::new());
    assert_eq!((versions.whose(of_preview, 1_001), versions.lets_in(of_site, 1_001)), (Whose::Preview, false));
    show(Some(crate::rollout::Split { new: Arc::clone(&eight), old: Arc::clone(&seven), percent: 10 }));
    assert_eq!((versions.whose(of_preview, 1_001), versions.lets_in(of_site, 1_001), versions.whose(of_site, 1_001)), (Whose::NotKnown, true, Whose::Site));
    versions.note(&[(7, Stands::OnSite, Vec::new()), (8, Stands::OnSite, Vec::new())], 1_060, &|_| Vec::new());
    show(None);
    versions.note(&[(7, Stands::OnSite, Vec::new()), (8, Stands::Preview, Vec::new())], 1_120, &|_| Vec::new());
    assert_eq!([1_120 + DRAINS, 1_121 + DRAINS].map(|now| versions.whose(of_site, now)), [Whose::Site, Whose::NotKnown]);
}

/// Through the door itself, with a version that goes live while its app is signed in.
#[test]
fn a_preview_that_gets_visitors_of_the_site_hears_that_it_changes() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let service = Service { host: HOST.to_string(), key: made_secret(store.proxy_root(), HOST, KEY).unwrap(), ..Service::default() };
    let server = Server::new(Mood::Good);
    settings::keep(store.proxy_root(), HOST, &server.settings()).unwrap();
    let _door = service.open_mail(&store, None).unwrap();
    service.versions.note(&[(5, Stands::Preview, Vec::new())], crate::clock::now(), &|_| Vec::new());
    let way = link(&store, HOST, 5, Stands::Preview, &[]).unwrap().mail;
    let mut stream = UnixStream::connect(&way.socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    hear(&mut reader);
    let login = azlin_sdt::text::base64_std(format!("\0{}\0{}", way.user, way.password).as_bytes());
    assert!(ask(&mut stream, &mut reader, &format!("AUTH PLAIN {login}")).starts_with("235 "));
    service.versions.answering.store(5, Ordering::Relaxed);
    assert!(ask(&mut stream, &mut reader, "MAIL FROM:<shop@b.example>").starts_with("451 4.3.2 "));
    let last = crate::relay::audit::newest(&store.mail_log_file(), 10).unwrap();
    assert_eq!((last.len(), last[0].kind.as_str()), (1, "changing"));
    assert!(held::read(&store, crate::clock::now()).unwrap().is_empty() && server.heard(0).is_empty());
}

/// A new version that does not start: the one before goes on answering, for days if nobody looks.
#[test]
fn the_version_that_answers_may_use_the_doors_for_as_long_as_it_answers() {
    let versions = Versions::default();
    // Of a version that is in no picture only its folder says which hosts it has.
    let note = |version: u64, now: u64| versions.note(&[(version, Stands::OnSite, vec![format!("h{version}.example.org")])], now, &|_| vec!["disk.example.org".to_string()]);
    note(7, 1_000);
    note(8, 1_060);
    note(8, 1_061 + STAYS);
    let is_on = |version: u64, now: u64| versions.lets_in(Caller { version, started: Stands::OnSite }, now);
    assert_eq!([0, 7, 8].map(|version| is_on(version, 1_061 + STAYS)), [false, false, true]);
    versions.answering.store(7, Ordering::Relaxed);
    assert!(is_on(7, 1_061 + STAYS), "at once, also after a new start of the proxy");
    note(8, 100_000);
    versions.answering.store(8, Ordering::Relaxed);
    note(8, 100_100);
    note(8, 100_100 + STAYS);
    assert!(is_on(7, 100_100 + STAYS), "its last requests end");
    note(8, 100_101 + STAYS);
    assert!(!is_on(7, 100_101 + STAYS) && is_on(8, 100_101 + STAYS));
    assert!(matches!((versions.listed(8, "h8.example.org"), versions.listed(8, "h7.example.org"), versions.listed(7, "h7.example.org")), (Listed::Yes, Listed::No, Listed::OldVersion)));
    versions.answering.store(7, Ordering::Relaxed);
    note(8, 200_000);
    assert!(matches!((versions.listed(7, "disk.example.org"), versions.listed(8, "disk.example.org")), (Listed::Yes, Listed::No)));
}

/// The app of a version reaches the hosts of its own list and no other, and the owner sees both.
#[test]
fn a_version_reaches_its_own_hosts_and_a_refused_one_is_written_down_once() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let stands = |version: u64| if version == 5 { Stands::Preview } else { Stands::OnSite };
    assert!(link(&store, HOST, 1, stands(1), &[]).unwrap().hosts.is_none(), "a version without a list has no such door");
    let names = ["localhost".to_string()];
    let way = link(&store, HOST, 4, stands(4), &names).unwrap().hosts.unwrap();
    assert_eq!((way.names.as_slice(), way.door.password == link(&store, HOST, 4, stands(4), &names).unwrap().mail.password), (&names[..], false));
    let key = made_secret(store.proxy_root(), HOST, KEY).unwrap();
    let mut service = Service { host: HOST.to_string(), key, ..Service::default() };
    service.versions.note(&[(4, stands(4), names.to_vec()), (5, stands(5), Vec::new())], crate::clock::now(), &|_| Vec::new());
    service.note(&store).unwrap();
    let _door = service.open_hosts(&store, None).unwrap();
    let ask = |version: u64, target: &str| {
        let door = link(&store, HOST, version, stands(version), &names).unwrap().hosts.unwrap().door;
        let login = azlin_sdt::text::base64_std(format!("{}:{}", door.user, door.password).as_bytes());
        let mut stream = UnixStream::connect(&door.socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(format!("CONNECT {target} HTTP/1.1\r\nProxy-Authorization: Basic {login}\r\n\r\n").as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line
    };
    // A name of the list that leads to this computer, another name, a version whose list does not have it, and one that is not on the site.
    for (version, target) in [(4, "localhost:443"), (4, "example.org:443"), (4, "example.org:443"), (4, "blog.example.org:443"), (5, "localhost:443"), (4, "localhost:25")] {
        assert_eq!(ask(version, target), "HTTP/1.1 403 Forbidden\r\n", "{version} {target}");
    }
    assert_eq!(ask(6, "localhost:443"), "HTTP/1.1 407 Proxy Authentication Required\r\n");
    let last = crate::relay::audit::newest(&store.hosts_log_file(), 10).unwrap();
    let said: Vec<(&str, &str)> = last.iter().rev().map(|line| (line.stmt.as_str(), line.kind.as_str())).collect();
    assert_eq!(said, [("localhost", "not-public"), ("example.org", "not-listed"), ("localhost", "not-listed"), ("localhost", "port")]);
    let written: serde_json::Value = serde_json::from_slice(&std::fs::read(store.hosts_file()).unwrap()).unwrap();
    assert_eq!(written, serde_json::json!([{ "version": 4, "hosts": ["localhost"] }]));
}

/// The list and the log are for the owner: neither of them keeps an app from its hosts, and a list that is not written yet is tried again.
#[test]
fn a_disk_that_takes_nothing_keeps_the_door_open() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let key = made_secret(store.proxy_root(), HOST, KEY).unwrap();
    let mut service = Service { host: HOST.to_string(), key, ..Service::default() };
    service.versions.note(&[(4, Stands::OnSite, vec!["api.example.org".to_string()])], 1, &|_| Vec::new());
    // A folder where the file should be.
    std::fs::create_dir_all(store.hosts_file().join("in-the-way")).unwrap();
    assert!(service.note(&store).is_err() && service.note(&store).is_err());
    for door in [service.open_hosts(&store, None).unwrap(), service.open_mail(&store, None).unwrap()] {
        assert!(UnixStream::connect(door.socket()).is_ok());
    }
    std::fs::remove_dir(store.hosts_file().join("in-the-way")).and_then(|()| std::fs::remove_dir(store.hosts_file())).unwrap();
    service.note(&store).unwrap();
    assert!(store.hosts_file().is_file());
}

#[test]
fn a_damaged_log_stops_nothing_and_goes_on_when_it_is_mended() {
    let dir = TempDir::new("outside");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    let file = store.hosts_log_file();
    let anchor = file.with_file_name("log.jsonl.anchor");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&anchor, "{").unwrap();
    std::fs::create_dir_all(store.mail_log_file().parent().unwrap()).unwrap();
    std::fs::write(store.mail_log_file().with_file_name("log.jsonl.anchor"), "{").unwrap();
    assert!(AuditLog::open(file.clone(), LOG_BYTES, LOG_FILES).is_err() && AuditLog::open(store.mail_log_file(), LOG_BYTES, LOG_FILES).is_err());
    let service = Service { host: HOST.to_string(), key: made_secret(store.proxy_root(), HOST, KEY).unwrap(), ..Service::default() };
    for door in [service.open_hosts(&store, None).unwrap(), service.open_mail(&store, None).unwrap()] {
        assert!(UnixStream::connect(door.socket()).is_ok());
    }
    let journal = Journal { host: HOST.to_string(), of: "hosts", file: file.clone(), log: Mutex::default() };
    let event = AuditEvent { site: HOST.to_string(), alias: "hosts".to_string(), stmt: "a.example.org".to_string(), kind: "not-listed".to_string(), decision: Decision::Deny, reason: String::new(), count: 1, rows: 0 };
    journal.append(&event, 1_800_000_000);
    assert!(!file.exists());
    std::fs::remove_file(&anchor).unwrap();
    journal.append(&event, 1_800_000_001);
    journal.append(&event, 1_800_000_002);
    assert_eq!(crate::relay::audit::newest(&file, 10).unwrap().iter().map(|line| line.ts).collect::<Vec<_>>(), [1_800_000_002, 1_800_000_001]);
}

#[test]
fn an_app_that_asks_for_ever_new_hosts_fills_no_log() {
    let mut lately = Lately::default();
    let mut look = |version: u64, name: usize, now: u64| lately.look(&hosts::Refused { version, host: format!("h{name}.example.org"), no: hosts::No::NotListed }, now);
    let now = 1_800_000_000;
    let seen: Vec<Seen> = (0..500).map(|name| look(1, name, now)).collect();
    assert!(seen[..MOST_REFUSED].iter().all(|one| *one == Seen::First) && seen[MOST_REFUSED] == Seen::FirstLeftOut && seen[MOST_REFUSED + 1..].iter().all(|one| *one == Seen::LeftOut));
    assert_eq!(look(2, 1, now), Seen::First, "another version has its own lines");
    assert_eq!([now + REFUSED_EVERY - 1, now + REFUSED_EVERY, now + REFUSED_EVERY].map(|now| look(1, 1, now)), [Seen::Before, Seen::First, Seen::Before]);
}

#[test]
fn a_mail_that_somebody_may_have_always_has_its_line() {
    let lines = Counts::default();
    let written = |outcome: &Outcome, count: u64| (0..count).filter(|_| is_written(HOST, &lines, outcome, 1_800_000_000_000)).count() as u64;
    assert_eq!(written(&Outcome::Held { to: String::new() }, LINES.most + 5), LINES.most);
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
