//! What a stranger can send: a server, or whoever may put an entry into a shared calendar or address book. The cases of the
//! security review of 22 December 2026 (landing/dav-core-f60e36dbd8-security.md). Each text is read in a moment, or refused.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use azul_storage::testing::TempDir;
use chrono::{NaiveDate, NaiveTime};
use chrono_tz::Tz;

use crate::{
    account::{account_test::MemoryRing, Accounts},
    client::{About, Client, Kind, Login},
    discover::{discover, DiscoverError, Found, Names, Question},
    doc::{Doc, DocError},
    event::{leave_out, view, Editor, Left, Shown},
    fake::{Fake, Ways},
    http::{Http, NetError, Request, Response},
    limits::SHOWN_BYTES_MAX,
    merge::{merge, same, Merged},
    shelf::{id_of, Item, Shelf},
    sync::{sync, Options},
    url::Url,
    xml::multistatus,
};

const BERLIN: Tz = Tz::Europe__Berlin;

/// `work` in the time a person would wait (an unoptimised build on a busy computer is ten times slower than the app).
fn soon<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let begin = azul_storage::testing::Worked::new();
    let out = work();
    assert!(begin.elapsed() < Duration::from_secs(30), "{what}: {:?}", begin.elapsed());
    out
}

fn end() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 31).unwrap()
}

fn event(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}

fn card(lines: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann\r\n{lines}END:VCARD\r\n")
}

fn shown(what: &str, raw: &str) -> Vec<Shown> {
    soon(what, || view(raw, BERLIN, end())).unwrap()
}

// ---- events ----

/// Every date of a series knows its zone: the name is there once.
#[test]
fn a_zone_with_a_very_long_name() {
    let long = "A".repeat(1_000_000);
    let series = event(&format!("DTSTART;TZID={long}:19900101T090000\r\nRRULE:FREQ=DAILY\r\nSUMMARY:x"));
    assert!(!shown("the name of nobody's zone", &series).is_empty());
    let slashes = "a/".repeat(500_000);
    assert_eq!(shown("a name of slashes", &event(&format!("DTSTART;TZID={slashes}x:20260101T090000\r\nSUMMARY:x"))).len(), 1);
}

#[test]
fn a_rule_with_very_long_lists_is_not_followed() {
    let list = vec!["1"; 4_000].join(",");
    let all = shown("the lists", &event(&format!("DTSTART:19900101T090000Z\r\nRRULE:FREQ=YEARLY;BYMONTH={list};BYMONTHDAY={list}\r\nSUMMARY:x")));
    assert_eq!(all.len(), 1, "its first date");
}

/// A series that is shown date by date has its words with each date: with long words, fewer dates.
#[test]
fn long_words_and_many_guests_of_a_series_shown_date_by_date() {
    let rule = "RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYSETPOS=1";
    let words = shown("the words", &event(&format!("DTSTART:20200101T090000Z\r\n{rule}\r\nDESCRIPTION:{}", "d".repeat(4_000_000))));
    let bytes: usize = words.iter().map(|s| s.notes.len()).sum();
    assert!(!words.is_empty() && bytes <= SHOWN_BYTES_MAX, "{} dates, {bytes} bytes", words.len());
    assert!(words.iter().all(|s| s.day > end() - chrono::Duration::days(60)), "the latest ones");
    let guests: String = (0..20_000).map(|i| format!("ATTENDEE:mailto:a{i:06}@example.org\r\n")).collect();
    let all = shown("the guests", &event(&format!("DTSTART:20200101T090000Z\r\n{rule}\r\n{guests}SUMMARY:x")));
    assert!(all.iter().all(|s| s.attendees.len() == 20_000) && !all.is_empty() && all.len() < 100, "{}", all.len());
}

#[test]
fn many_zones_and_very_many_dates_left_out() {
    let zone = |name: &str| {
        format!(
            "BEGIN:VTIMEZONE\r\nTZID:{name}\r\nBEGIN:STANDARD\r\nDTSTART:00010101T000000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0100\r\n\
             RRULE:FREQ=YEARLY;BYMONTH=1,6\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n"
        )
    };
    let calendar = |zones: &str, event: &str| format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{zones}BEGIN:VEVENT\r\nUID:e1\r\n{event}SUMMARY:x\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    let zones: String = (0..8_000).map(|n| zone(&format!("z{n}"))).collect();
    assert_eq!(shown("the zones", &calendar(&zones, "DTSTART:20260101T090000Z\r\n")).len(), 1);
    let left_out = format!("EXDATE;TZID=Our office:{}\r\n", vec!["20200101T090000"; 10_000].join(",")).repeat(5);
    let series = format!("DTSTART;TZID=Our office:20260101T090000\r\nRRULE:FREQ=DAILY\r\n{left_out}");
    assert!(!shown("the dates", &calendar(&zone("Our office"), &series)).is_empty());
}

/// A changed date stands before the series in the text (the order is free); another changed date is deleted.
#[test]
fn a_deleted_date_stays_deleted_when_a_changed_one_stands_first() {
    let date = |day: &str, title: &str| {
        format!("BEGIN:VEVENT\r\nUID:e1\r\nRECURRENCE-ID:{day}T090000Z\r\nDTSTART:{day}T100000Z\r\nDTEND:{day}T110000Z\r\nSUMMARY:{title}\r\nEND:VEVENT\r\n")
    };
    let raw = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}{}BEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20260601T090000Z\r\nDTEND:20260601T100000Z\r\n\
         RRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Tea\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        date("20260602", "Second"),
        date("20260603", "Third")
    );
    let editor = Editor { zone: BERLIN, now: end().and_time(NaiveTime::MIN), me: &[] };
    let third = shown("the dates", &raw).into_iter().find(|s| s.title == "Third").unwrap();
    let Left::Text(text) = leave_out(&raw, &third.which, &editor).unwrap() else { panic!() };
    let all = shown("the rest", &text);
    let whole = all.iter().find(|s| s.repeat.is_some()).unwrap();
    assert!(whole.except.contains(&NaiveDate::from_ymd_opt(2026, 6, 3).unwrap()), "the third of June is back: {:?}", whole.except);
    assert!(all.iter().any(|s| s.title == "Second") && !text.contains("SUMMARY:Third"));
}

/// Alarms are told apart by what they say; of very many, each is one of its own.
#[test]
fn very_many_alarms() {
    let alarms = |seconds: usize, n: usize| -> String {
        (0..n).map(|i| format!("BEGIN:VALARM\r\nUID:{seconds}-{i}\r\nACTION:DISPLAY\r\nTRIGGER:-PT{}S\r\nEND:VALARM\r\n", seconds + i)).collect()
    };
    let text = |title: &str, alarms: String| event(&format!("DTSTART:20260601T090000Z\r\nSUMMARY:{title}\r\n{alarms}DTEND:20260601T100000Z"));
    for (known, now) in [(2_000, 2_000), (100, 4_000), (0, 4_000)] {
        let (base, mine, theirs) = (text("Tea", alarms(0, known)), text("Coffee", alarms(0, known)), text("Tea", alarms(100_000, now)));
        let merged = soon("the alarms", || merge(Some(&base), &mine, &theirs));
        assert!(matches!(&merged, Merged::Both(text) if text.contains("SUMMARY:Coffee")), "{known} {now}");
    }
}

/// One line with ten thousand dates in a zone with a name of a million letters.
#[test]
fn a_long_name_of_a_zone_and_very_many_dates() {
    let left_out = format!("EXDATE;TZID={}:{}", "A".repeat(1_000_000), vec!["20260601T090000"; 10_000].join(","));
    let raw = event(&format!("DTSTART:20260601T090000Z\r\nRRULE:FREQ=DAILY\r\n{left_out}\r\nSUMMARY:x"));
    assert!(!shown("the dates", &raw).is_empty());
}

// ---- cards ----

/// All lines in one group: each line has the labels of its group beside it.
#[test]
fn very_many_lines_and_labels_of_one_group() {
    let lines: String = (0..10_000).map(|i| format!("a.TEL:{i}\r\na.X-ABLABEL:x{i}\r\n")).collect();
    let (one, two) = (card(&lines), card(&format!("{lines}NOTE:new\r\n")));
    assert!(!soon("one group", || same(&one, &two)));
    let other = one.replace("a.X-ABLABEL:x9999", "a.X-ABLABEL:y");
    assert!(!soon("the last label is another one", || same(&one, &other)));
    let Merged::Both(text) = soon("a merge", || merge(Some(&one), &one.replace("FN:Ann", "FN:Bea"), &other)) else { panic!() };
    assert!(text == other.replace("FN:Ann", "FN:Bea"), "nothing else is another");
}

#[test]
fn a_list_of_very_many_values() {
    let values = format!("CATEGORIES:{}\r\n", vec!["a"; 2_000_000].join(","));
    let params = format!("CATEGORIES;X-A={}:{}\r\n", "p".repeat(100_000), vec!["b"; 100_000].join(","));
    for line in [values, params] {
        let (one, two) = (card(&line), card(&format!("{line}NOTE:new\r\n")));
        assert!(!soon("the values", || same(&one, &two)));
        let Merged::Both(text) = soon("a merge", || merge(Some(&one), &one.replace("FN:Ann", "FN:Bea"), &two)) else { panic!() };
        assert!(text == two.replace("FN:Ann", "FN:Bea"));
    }
}

#[test]
fn a_text_of_line_ends_is_refused() {
    let raw = "\r\n".repeat(4 * 1024 * 1024);
    assert_eq!(soon("the line ends", || Doc::parse(&raw).map(drop)), Err(DocError::TooLarge));
}

/// A strange contact in a shared address book, as large as may be, is changed there and synced here.
#[test]
fn a_strangers_contact_in_a_sync() {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
    let book = server.collection(Kind::Contacts, "book");
    let lines: String = (0..5_000).map(|i| format!("a.TEL:{i}\r\na.X-ABLABEL:x\r\n")).collect();
    let device = Device::new(server.clone(), &book);
    server.write(&book, "1.vcf", Some(&card(&lines)));
    soon("the first sync", || device.sync()).unwrap();
    server.write(&book, "1.vcf", Some(&card(&format!("{lines}NOTE:new\r\n"))));
    soon("after a change", || device.sync()).unwrap();
    assert!(device.texts()[0].contains("NOTE:new"));
}

// ---- answers ----

fn answer(inner: &str) -> String {
    format!("<d:multistatus xmlns:d=\"DAV:\">{inner}</d:multistatus>")
}

#[test]
fn an_answer_with_a_very_long_namespace() {
    let xml = format!("<d:multistatus xmlns:d=\"DAV:\" xmlns:x=\"{}\">{}</d:multistatus>", "u".repeat(100_000), "<x:a/>".repeat(100_000));
    assert!(soon("the namespace", || multistatus(xml.as_bytes())).unwrap().said.is_empty());
}

/// Too much is said of many addresses at once: they are named, and each is asked for on its own.
#[test]
fn an_answer_that_speaks_of_very_many_addresses() {
    let of = |hrefs: usize, name: usize| {
        let prop = format!("<d:propstat><d:prop><d:displayname>{}</d:displayname></d:prop></d:propstat>", "n".repeat(name));
        multistatus(answer(&format!("<d:response>{}{prop}</d:response>", "<d:href>/a</d:href>".repeat(hrefs))).as_bytes()).unwrap().said
    };
    let many = soon("the addresses", || of(2_000, 1_000_000));
    assert!(many.len() == 2_000 && many.iter().all(|said| said.props.is_empty()));
    assert!(of(3, 10).iter().all(|said| said.props.len() == 1));
    assert_eq!(of(1, 6_000_000)[0].props.len(), 1, "one address may say much");
}

#[test]
fn an_element_with_very_many_attributes_is_refused() {
    let of = |n: usize| {
        let attrs: String = (0..n).map(|i| format!(" a{i}=\"&gt;'=\"")).collect();
        multistatus(format!("<d:multistatus xmlns:d=\"DAV:\"{attrs}/>").as_bytes())
    };
    assert!(soon("the attributes", || of(300_000)).is_err());
    assert!(of(100).is_ok());
    // signs in texts and comments are none
    let signs = "a=\"b ".repeat(1_000);
    let said = format!("<!-- {signs} --><d:response><d:href>/a</d:href><d:x>{signs}<![CDATA[<a {signs}>]]></d:x></d:response>");
    assert_eq!(multistatus(answer(&said).as_bytes()).unwrap().said.len(), 1);
}

// ---- the password ----

/// A DNS answer that names a host of a stranger.
struct Records(&'static str);

impl Names for Records {
    fn srv(&self, _: &str) -> Vec<(String, u16)> {
        vec![(self.0.into(), 443)]
    }

    fn txt(&self, _: &str) -> Vec<String> {
        vec![format!("path=https://{}/", self.0)]
    }
}

/// Servers by their host, and which of them got a password.
struct Hosts(Vec<Fake>, Mutex<Vec<String>>);

impl Hosts {
    fn of(hosts: &[(&str, &[Kind])]) -> Arc<Hosts> {
        let server = |(host, kinds): &(&str, &[Kind])| {
            let server = Fake::new(host, "ann@example.org", "pw", Ways::default());
            for kind in *kinds {
                let _ = server.collection(*kind, "home");
            }
            server
        };
        Arc::new(Hosts(hosts.iter().map(server).collect(), Mutex::default()))
    }
}

impl Http for Hosts {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        if request.headers.iter().any(|(name, _)| *name == "Authorization") {
            self.1.lock().unwrap().push(request.url.host().to_string());
        }
        self.0.iter().find(|s| s.host == request.url.host()).map_or(Err(NetError::Offline("no such host".into())), |s| s.send(request))
    }
}

/// Somebody in the network answers the DNS question with a host of his own. The domain's own server has what is looked for, so
/// nobody is asked for a word on that host; and it never sees the password, whatever the domain has.
#[test]
fn a_false_service_record_gets_no_password() {
    const BOTH: &[Kind] = &[Kind::Contacts, Kind::Events];
    let question = Question { address: "ann@example.org".into(), password: "pw".into(), ..Question::default() };
    // also a host below the domain: a mail provider may give such names to its customers
    for (own, asks, evil) in [(BOTH, false, "evil.example"), (&[Kind::Contacts][..], true, "evil.example"), (&[][..], true, "evil.example"), (&[][..], true, "evil.example.org")] {
        let hosts = Hosts::of(&[("example.org", own), (evil, BOTH)]);
        let http: Arc<dyn Http> = hosts.clone();
        match discover(&question, &http, &Records(evil)) {
            Ok(found) => assert!(!asks && found.hosts == ["example.org"], "{:?}", found.hosts),
            Err(e) => assert!(asks && e == DiscoverError::OtherHost(evil.into()), "{own:?}: {e:?}"),
        }
        assert!(!hosts.1.lock().unwrap().iter().any(|host| host == evil), "{own:?}");
    }
}

// ---- files ----

/// A thousand books with the longest names and addresses: the account can be read again.
#[test]
fn an_account_with_very_many_books_can_be_read_again() {
    let dir = TempDir::new("dav-stranger");
    let accounts = Accounts::new(dir.path());
    let about = |n: usize| About {
        url: Some(Url::parse(&format!("https://dav.example.org/{}{n}/", "p".repeat(4_000))).unwrap()),
        name: "\u{1F600}".repeat(200),
        ..About::default()
    };
    let all: Vec<(Kind, About)> = (0..1_000).map(|n| (Kind::Contacts, about(n))).collect();
    let found = Found { user: "me".into(), hosts: vec!["dav.example.org".into()], collections: all, ..Found::default() };
    let ring = MemoryRing::default();
    let account = accounts.add("me", &found, &[], "pw", &ring, |_, _| true).unwrap();
    let more: Vec<About> = (0..2_000).map(about).collect();
    accounts.listed(&account.id, Kind::Contacts, &more).unwrap();
    let (all, problems) = accounts.load();
    assert!(all.len() == 1 && problems.is_empty(), "{problems:?}");
}

/// A contact of seven million control characters (each is six bytes in the file), and a change of it that is sent.
#[test]
fn a_very_large_entry_can_be_read_again() {
    let dir = TempDir::new("dav-stranger");
    let shelf = Shelf::new(dir.path(), "c1", Kind::Contacts);
    let url = Url::parse("https://dav.example.org/book/1.vcf").unwrap();
    let id = id_of(&url);
    let text = card(&format!("NOTE:{}\r\n", "\u{1}".repeat(7_000_000)));
    shelf.update(&id, |_| Ok(Some(Item::from_server(&url, "\"1\"", &text)))).unwrap();
    shelf.change(&id, |t| Ok(t.replace("FN:Ann", "FN:Bea"))).unwrap();
    for name in ["FN:Bea", "FN:Cleo", "FN:Dora"] {
        shelf.update(&id, |item| Ok(item.map(|mut item| { item.sending(Some(&text.replace("FN:Ann", name))); item }))).unwrap();
        assert!(shelf.read(&id).unwrap().unwrap().text().unwrap().contains("FN:Bea"));
    }
}

// ---- a server that stumbles over one entry ----

/// Its answer is no XML when this entry is in it.
struct Breaks(Arc<Fake>);

impl Http for Breaks {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        let broken = request.method == "GET" && request.url.path().ends_with("/n3.vcf") || String::from_utf8_lossy(&request.body).contains("/n3.vcf</d:href>");
        let mut answer = self.0.send(request)?;
        if broken {
            answer = Response { status: 207, headers: Vec::new(), body: b"<d:multistatus xmlns:d=\"DAV:\">\x01".to_vec() };
        }
        Ok(answer)
    }
}

#[test]
fn one_entry_that_breaks_the_answer_does_not_stop_the_others() {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
    let book = server.collection(Kind::Contacts, "book");
    for n in 0..60 {
        server.write(&book, &format!("n{n}.vcf"), Some(&format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u{n}\r\nFN:N{n}\r\nEND:VCARD\r\n")));
    }
    let device = Device::new(Arc::new(Breaks(server.clone())), &book);
    device.shelf.add(&book, &card("").replace("UID:u1", "UID:mine")).unwrap();
    device.sync().unwrap();
    assert_eq!((device.texts().len(), server.entries(&book).len()), (60, 61), "59 came, and the one made here went there");
}

// ---- a slow server ----

struct Device {
    _dir: TempDir,
    shelf: Shelf,
    client: Client,
    book: Url,
}

impl Device {
    fn new(http: Arc<dyn Http>, book: &Url) -> Device {
        let dir = TempDir::new("dav-stranger");
        let login = Login { user: "me".into(), password: "pw".into() };
        let client = Client::new(http, Some(login), vec!["dav.example.org".into()]);
        Device { shelf: Shelf::new(dir.path(), "c1", Kind::Contacts), client, book: book.clone(), _dir: dir }
    }

    fn sync(&self) -> Result<(), crate::sync::SyncError> {
        sync(&self.client, &self.shelf, &self.book, &Options { retry_refused: false, copy_title: &|t| t.to_string(), stop: &|| false }).1
    }

    fn texts(&self) -> Vec<String> {
        self.shelf.load().unwrap().items.values().filter_map(|i| i.text().map(str::to_string)).collect()
    }
}

/// Keeps the first DELETE and says "timeout".
struct Slow {
    server: Arc<Fake>,
    armed: AtomicBool,
    held: Mutex<Option<Request>>,
}

impl Http for Slow {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        if request.method == "DELETE" && self.armed.swap(false, Ordering::SeqCst) {
            *self.held.lock().unwrap() = Some(request.clone());
            return Err(NetError::Timeout);
        }
        self.server.send(request)
    }
}

/// Undo of a deletion, and the deletion is done after the next look; the sync after that comes in the rhythm of the apps, a
/// quarter of an hour later.
#[test]
fn undo_and_a_slow_deletion_with_a_quarter_of_an_hour_between_two_syncs() {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
    let book = server.collection(Kind::Contacts, "book");
    server.write(&book, "1.vcf", Some(&card("")));
    let slow = Arc::new(Slow { server: server.clone(), armed: AtomicBool::new(true), held: Mutex::default() });
    let device = Device::new(slow.clone(), &book);
    device.sync().unwrap();
    let id = device.shelf.load().unwrap().items.into_keys().next().unwrap();
    device.shelf.delete(&id).unwrap();
    assert!(device.sync().is_err());
    assert!(device.shelf.undelete(&id).unwrap());
    device.sync().unwrap(); // the entry is still there
    let request = slow.held.lock().unwrap().take().unwrap();
    assert!(server.send(&request).unwrap().status < 300);
    device.shelf.update(&id, |item| Ok(item.map(|item| Item { sent_at: item.sent_at.map(|at| at - 900), ..item }))).unwrap();
    device.sync().unwrap();
    device.sync().unwrap();
    assert_eq!((device.texts().len(), server.entries(&book).len()), (1, 1), "the person took the deletion back");
}
