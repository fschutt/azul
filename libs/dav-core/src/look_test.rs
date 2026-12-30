//! What the second look of the independent review found (landing/dav-core-662b9732e1.md), each case as a test, and its two games:
//! one person gets what was wished, two people who change different things both do.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use azul_pim::rrule::{Freq, RepeatEnd, Rule};
use azul_storage::testing::TempDir;
use chrono::{NaiveDate, NaiveTime};
use chrono_tz::Tz;

use crate::{
    account::account_test::{added, MemoryRing},
    account::Accounts,
    client::{Client, Kind, Login},
    event::{edit, leave_out, view, Editor, Left, Shown, Which},
    fake::{Fake, Fault, Ways},
    http::{Http, NetError, Request, Response},
    merge::{merge, merge_sent, Merged},
    round::round,
    shelf::{id_of, Item, Shelf},
    sync::{sync, Options, Report, SyncError},
    url::Url,
};

type Hook = Box<dyn Fn(&Request, &Fake) -> Result<Response, NetError> + Send + Sync>;

struct Between {
    server: Arc<Fake>,
    hook: Hook,
}

impl Http for Between {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        (self.hook)(request, &self.server)
    }
}

fn no() -> bool {
    false
}

fn title(t: &str) -> String {
    format!("{t} (mine)")
}

struct Dev {
    _dir: TempDir,
    shelf: Shelf,
    client: Client,
    at: Url,
}

impl Dev {
    fn new(http: Arc<dyn Http>, at: &Url, kind: Kind) -> Dev {
        let dir = TempDir::new("dav-review2");
        let login = Login { user: "me".into(), password: "pw".into() };
        Dev { shelf: Shelf::new(dir.path(), "c1", kind), client: Client::new(http, Some(login), vec!["dav.example.org".into()]), at: at.clone(), _dir: dir }
    }

    fn sync(&self) -> (Report, Result<(), SyncError>) {
        sync(&self.client, &self.shelf, &self.at, &Options { retry_refused: false, copy_title: &title, stop: &no })
    }

    fn texts(&self) -> BTreeMap<String, String> {
        self.shelf.load().unwrap().items.into_iter().filter_map(|(id, i)| Some((id, i.text()?.to_string()))).collect()
    }

    fn lines(&self) -> Vec<String> {
        lines(self.texts().values())
    }

    fn only(&self) -> String {
        let all = self.texts();
        assert_eq!(all.len(), 1, "{all:?}");
        all.into_keys().next().unwrap()
    }

    /// Ten minutes go by.
    fn waits(&self, id: &str) {
        self.shelf.update(id, |item| Ok(item.map(|item| Item { sent_at: item.sent_at.map(|at| at - 600), ..item }))).unwrap();
    }

    fn set(&self, id: &str, from: &str, to: &str) {
        self.shelf
            .change(id, |t| {
                assert!(t.contains(from), "{from} in {t}");
                Ok(t.replace(from, to))
            })
            .unwrap();
    }
}

/// What the entries say, without what every card has.
fn lines<'a>(texts: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut all: Vec<String> = texts
        .map(|t| t.lines().filter(|l| ["FN", "TEL", "SUMMARY", "NOTE", "COMMENT"].iter().any(|n| l.starts_with(n))).collect::<Vec<_>>().join(" | "))
        .collect();
    all.sort();
    all
}

fn card(uid: &str, lines: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\n{lines}\r\nEND:VCARD\r\n")
}

fn fake(ways: Ways) -> (Arc<Fake>, Url) {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", ways));
    let book = server.collection(Kind::Contacts, "book");
    (server, book)
}

const LOST_THIRD: [Fault; 3] = [Fault::None, Fault::None, Fault::After];
const NEVER_THIRD: [Fault; 3] = [Fault::None, Fault::None, Fault::Before];

/// Keeps the first request with `method`, says "timeout", and hands it over when it is told to.
struct Slow {
    server: Arc<Fake>,
    method: &'static str,
    armed: AtomicBool,
    held: Mutex<Option<Request>>,
}

impl Slow {
    fn new(server: &Arc<Fake>, method: &'static str) -> Arc<Slow> {
        Arc::new(Slow { server: server.clone(), method, armed: AtomicBool::new(true), held: Mutex::default() })
    }

    /// The request arrives now.
    fn arrives(&self) -> u16 {
        let request = self.held.lock().unwrap().take().unwrap();
        self.server.send(&request).unwrap().status
    }
}

impl Http for Slow {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        if request.method == self.method && self.armed.swap(false, Ordering::SeqCst) {
            *self.held.lock().unwrap() = Some(request.clone());
            return Err(NetError::Timeout);
        }
        self.server.send(request)
    }
}

// ---- what was sent ----

/// The server works on the DELETE longer than the client waits; the person presses Undo; the next sync still sees the entry.
#[test]
fn look_01_undo_and_the_deletion_arrives_after_the_look() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let slow = Slow::new(&server, "DELETE");
    let a = Dev::new(slow.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.only();
    a.shelf.delete(&id).unwrap();
    assert!(a.sync().1.is_err());
    assert!(a.shelf.undelete(&id).unwrap());
    a.sync().1.unwrap();
    let _ = slow.arrives();
    let (_, r) = a.sync();
    r.unwrap();
    a.sync().1.unwrap();
    assert_eq!(a.lines(), ["FN:Ann"]);
}

/// The same with a change that was taken back: this one is meant to work.
#[test]
fn look_02_a_change_taken_back_arrives_after_the_look() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let slow = Slow::new(&server, "PUT");
    let a = Dev::new(slow.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.only();
    a.set(&id, "FN:Ann", "FN:Bea");
    assert!(a.sync().1.is_err());
    a.set(&id, "FN:Bea", "FN:Ann");
    a.sync().1.unwrap();
    let _ = slow.arrives();
    a.sync().1.unwrap();
    a.sync().1.unwrap();
    assert_eq!(a.lines(), ["FN:Ann"]);
    assert_eq!(lines(server.entries(&book).values()), ["FN:Ann"]);
}

/// A change on the phone does not get through, the person takes it back there and makes it on the computer.
#[test]
fn look_03_the_same_words_from_another_device_a_few_minutes_later() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann\r\nTEL:1")));
    let (phone, computer) = (Dev::new(server.clone(), &book, Kind::Contacts), Dev::new(server.clone(), &book, Kind::Contacts));
    phone.sync().1.unwrap();
    computer.sync().1.unwrap();
    let id = phone.only();
    phone.set(&id, "TEL:1", "TEL:2");
    server.fail(&NEVER_THIRD);
    assert!(phone.sync().1.is_err());
    server.heal();
    phone.set(&id, "TEL:2", "TEL:1");
    phone.sync().1.unwrap();
    phone.waits(&id);
    computer.set(&id, "TEL:1", "TEL:2");
    computer.sync().1.unwrap();
    let (_, r) = phone.sync();
    r.unwrap();
    computer.sync().1.unwrap();
    assert_eq!(lines(server.entries(&book).values()), ["FN:Ann | TEL:2"]);
}

/// The change never arrived and was taken back; another device deletes the contact.
#[test]
fn look_04_a_deletion_elsewhere_after_a_change_that_was_taken_back() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let (a, b) = (Dev::new(server.clone(), &book, Kind::Contacts), Dev::new(server.clone(), &book, Kind::Contacts));
    a.sync().1.unwrap();
    b.sync().1.unwrap();
    let id = a.only();
    a.set(&id, "FN:Ann", "FN:Bea");
    server.fail(&NEVER_THIRD);
    assert!(a.sync().1.is_err());
    server.heal();
    a.set(&id, "FN:Bea", "FN:Ann");
    a.sync().1.unwrap();
    a.waits(&id);
    b.shelf.delete(&id).unwrap();
    b.sync().1.unwrap();
    a.sync().1.unwrap();
    b.sync().1.unwrap();
    assert!(server.entries(&book).is_empty());
}

/// A multiget that says nothing about one entry, and a GET that says 403: the others are sent all the same.
#[test]
fn look_09_one_entry_nobody_can_look_at_holds_up_no_other() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "a.vcf", Some(&card("u1", "FN:Ann")));
    let odd = Arc::new(AtomicBool::new(false));
    let is_odd = odd.clone();
    let http = Between {
        server: server.clone(),
        hook: Box::new(move |request, server| {
            if !is_odd.load(Ordering::SeqCst) {
                return server.send(request);
            }
            if request.url.path().ends_with("/a.vcf") {
                return if request.method == "PUT" { Err(NetError::Timeout) } else { Ok(Response { status: 403, ..Response::default() }) };
            }
            let mut request = request.clone();
            request.body = String::from_utf8(request.body).unwrap().replace("<d:href>/dav/card/me/book/a.vcf</d:href>", "").into_bytes();
            server.send(&request)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.only();
    a.set(&id, "FN:Ann", "FN:Anna");
    odd.store(true, Ordering::SeqCst);
    assert!(a.sync().1.is_err());
    for n in 0..5 {
        a.shelf.add(&book, &card(&format!("n{n}"), &format!("FN:N{n}"))).unwrap();
    }
    for _ in 0..3 {
        let _ = a.sync();
    }
    assert_eq!(server.entries(&book).len(), 6);
}

// ---- files and accounts ----

#[test]
fn look_10_a_file_that_was_set_aside() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let a = Dev::new(server.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.only();
    a.set(&id, "FN:Ann", "FN:Private word");
    let file = a.shelf.dir().join("items").join(format!("{id}.json"));
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, &text[..text.len() - 3]).unwrap();
    let (report, r) = a.sync();
    r.unwrap();
    a.shelf.clear().unwrap();
    assert_eq!(report.unusable, 1, "it is said");
    let left: Vec<String> = std::fs::read_dir(a.shelf.dir().join("broken")).map(|d| d.flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "clear takes every entry away");
}

/// The path of an account moved; the list of the books is asked for too.
#[test]
fn look_11_a_book_that_moved_is_offered_once() {
    let dir = TempDir::new("dav-review2");
    let server = Arc::new(Fake::new("example.org", "ann@example.org", "pw", Ways::default()));
    let _ = server.collection(Kind::Contacts, "book");
    let _ = server.collection(Kind::Events, "home");
    let accounts = Accounts::new(dir.path());
    let id = added(&accounts, &server, &MemoryRing::default()).id;
    accounts
        .update(&id, |a| {
            // added when the books were there: the ids are made of the old address too
            for c in &mut a.collections {
                c.url = c.url.replace("/dav/", "/old/");
                let url = Url::parse(&c.url).unwrap();
                c.id = crate::shelf::uuid_of(&["collection", &a.id, &url.origin(), &url.key()]);
            }
            for (_, home) in &mut a.homes {
                *home = home.replace("/dav/", "/old/");
            }
        })
        .unwrap();
    let http: Arc<dyn Http> = server.clone();
    let done = round(&accounts, &id, Kind::Contacts, &http, "pw", true, &Options { retry_refused: false, copy_title: &title, stop: &no });
    let account = done.account.unwrap();
    let books: Vec<(String, bool, bool)> = account.of(Kind::Contacts).map(|c| (c.url.clone(), c.chosen, c.gone)).collect();
    assert_eq!(books.len(), 1);
}

// ---- alarms ----

fn event(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}

const BERLIN: Tz = Tz::Europe__Berlin;

fn d(m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, day).unwrap()
}

fn t(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).unwrap()
}

fn views(raw: &str) -> Vec<Shown> {
    let mut all = view(raw, BERLIN, d(12, 31)).unwrap();
    all.sort_by_key(|s| (s.which.clone(), s.day));
    all
}

fn editor() -> Editor<'static> {
    Editor { zone: BERLIN, now: d(6, 1).and_time(t(8, 0)), me: &[] }
}

fn change(raw: &str, which: &Which, f: impl Fn(&mut Shown)) -> String {
    let before = views(raw).into_iter().find(|s| s.which == *which).unwrap();
    let mut after = before.clone();
    f(&mut after);
    edit(raw, &before, &after, &editor()).unwrap()
}

fn with_alarm(trigger: &str, more: &str) -> String {
    event(&format!(
        "DTSTART:20260601T090000Z\r\nDTEND:20260601T100000Z\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:Tea\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Tea\r\nTRIGGER:{trigger}\r\n{more}END:VALARM"
    ))
}

/// The phone rang and marked the alarm as seen; here the reminder is taken off the same event.
#[test]
fn look_20_a_reminder_taken_off_here_and_seen_there() {
    let base = with_alarm("-PT15M", "");
    let mine = change(&base, &Which::Whole, |s| s.reminder = None);
    let theirs = with_alarm("-PT15M", "ACKNOWLEDGED:20260608T085000Z\r\n");
    let merged = merge(Some(&base), &mine, &theirs);
    assert!(!matches!(merged, Merged::Conflict), "a second event for a reminder that was seen");
}

/// A weekly event the phone marks as seen every week; here the reminder gets another time.
#[test]
fn look_21_a_reminder_changed_here_and_seen_there_again() {
    let base = with_alarm("-PT15M", "ACKNOWLEDGED:20260601T085000Z\r\n");
    let mine = change(&base, &Which::Whole, |s| s.reminder = Some(60));
    let theirs = with_alarm("-PT15M", "ACKNOWLEDGED:20260608T085000Z\r\n");
    let merged = merge(Some(&base), &mine, &theirs);
    assert!(!matches!(merged, Merged::Conflict), "a second series for a reminder that was seen");
}

/// The same on two devices and a server: how many events are there in the end.
#[test]
fn look_22_the_same_through_a_sync() {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
    let cal = server.collection(Kind::Events, "home");
    server.write(&cal, "1.ics", Some(&with_alarm("-PT15M", "ACKNOWLEDGED:20260601T085000Z\r\n")));
    let a = Dev::new(server.clone(), &cal, Kind::Events);
    a.sync().1.unwrap();
    let id = a.only();
    a.shelf.change(&id, |raw| Ok(change(raw, &Which::Whole, |s| s.reminder = Some(60)))).unwrap();
    server.write(&cal, "1.ics", Some(&with_alarm("-PT15M", "ACKNOWLEDGED:20260608T085000Z\r\n")));
    a.sync().1.unwrap();
    assert_eq!(server.entries(&cal).len(), 1);
}

/// Two alarms: matching them by what they say, by their UID and by their order.
#[test]
fn look_23_two_alarms_and_a_change_of_each() {
    let two = |a: &str, b: &str| {
        event(&format!(
            "DTSTART:20260601T090000Z\r\nDTEND:20260601T100000Z\r\nSUMMARY:Tea\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:{a}\r\nEND:VALARM\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:{b}\r\nEND:VALARM"
        ))
    };
    let triggers = |t: &str| -> Vec<String> { t.lines().filter_map(|l| l.strip_prefix("TRIGGER:")).map(str::to_string).collect() };
    let base = two("-PT15M", "-PT1H");
    let Merged::Both(text) = merge(Some(&base), &two("-PT10M", "-PT1H"), &two("-PT15M", "-PT2H")) else { panic!("conflict") };
    assert_eq!(triggers(&text), ["-PT10M", "-PT2H"]);
    // one taken out here, the other changed there
    let one = event("DTSTART:20260601T090000Z\r\nDTEND:20260601T100000Z\r\nSUMMARY:Tea\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT1H\r\nEND:VALARM");
    let merged = merge(Some(&base), &one, &two("-PT15M", "-PT2H"));
    let Merged::Both(text) = merged else { panic!("conflict") };
    assert_eq!(triggers(&text), ["-PT2H"]);
}

// ---- events ----

/// The form gives an event at least a quarter of an hour (editor_ui.rs: `length.max(15)`).
#[test]
fn look_30_a_night_train_at_ten_to_midnight_leaves_earlier() {
    let raw = event("DTSTART;TZID=Europe/Berlin:20260615T235000\r\nDTEND;TZID=Europe/Berlin:20260616T060000\r\nSUMMARY:Train");
    let shown = views(&raw).remove(0);
    let length = (shown.end - shown.start).num_minutes().max(15);
    let text = change(&raw, &Which::Whole, |s| {
        s.start = t(23, 30);
        s.end = t(23, 30) + chrono::Duration::minutes(length);
    });
    let end = text.lines().find(|l| l.starts_with("DTEND;TZID")).unwrap();
    assert!(end.ends_with("20260616T054000"), "six hours and ten minutes, as before");
}

/// Several events in one entry: a change of the first one leaves the others alone.
#[test]
fn look_31_several_events_in_one_entry() {
    let one = "BEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20260601T090000Z\r\nDTEND:20260601T100000Z\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:One\r\nEND:VEVENT\r\n";
    let two = "BEGIN:VEVENT\r\nUID:e2\r\nDTSTART:20260603T090000Z\r\nDTEND:20260603T100000Z\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:Two\r\nEND:VEVENT\r\n\
               BEGIN:VEVENT\r\nUID:e2\r\nRECURRENCE-ID:20260610T090000Z\r\nDTSTART:20260610T150000Z\r\nDTEND:20260610T160000Z\r\nSUMMARY:Two, later\r\nEND:VEVENT\r\n";
    let raw = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{one}{two}END:VCALENDAR\r\n");
    let ended = change(&raw, &Which::Whole, |s| s.repeat = Some(Rule::new(Freq::Weekly).with_end(RepeatEnd::Until(d(6, 15)))));
    let days: Vec<(NaiveDate, NaiveTime)> = views(&raw).iter().filter(|s| s.title == "Two, later").map(|s| (s.day, s.start)).collect();
    assert_eq!(days, [(d(6, 10), t(17, 0))]);
    let series = views(&raw).into_iter().find(|s| s.title == "Two").unwrap();
    assert!(series.except.contains(&d(6, 10)), "the date that was changed is not shown twice");
    assert!(ended.contains("SUMMARY:Two, later"), "a changed date of another event is gone");
}

/// Twice the same event in one entry: deleting it leaves no calendar without an event.
#[test]
fn look_32_the_same_event_twice_in_one_entry_is_deleted() {
    let one = "BEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20260601T090000Z\r\nSUMMARY:One\r\nEND:VEVENT\r\n";
    let raw = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{one}{one}END:VCALENDAR\r\n");
    let left = leave_out(&raw, &Which::Whole, &editor()).unwrap();
    assert!(matches!(&left, Left::Nothing) || matches!(&left, Left::Text(t) if t.contains("VEVENT")));
}

// ---- cards ----

fn renamed(raw: &str, f: impl Fn(&mut azcontacts_core::contact::Contact)) -> String {
    let mut after = crate::contacts::contact_of("x", raw).unwrap();
    f(&mut after);
    crate::contacts::edited("x", raw, &after, "20261221T220000Z").unwrap()
}

/// A company's card with an empty name, as many programs write it, gets a person's name.
#[test]
fn look_40_a_name_for_a_card_with_an_empty_one() {
    let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:;;;;\r\nFN:Werft\r\nORG:Werft\r\nEND:VCARD\r\n";
    let text = renamed(raw, |c| {
        c.given = "Ann".into();
        c.family = "Weber".into();
    });
    assert_eq!(text.lines().filter(|l| l.starts_with("N:")).count(), 1, "a card has one N");
}

#[test]
fn look_41_a_name_for_a_card_with_an_empty_fn() {
    let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:Weber;Ann;;;\r\nFN:\r\nEND:VCARD\r\n";
    let text = renamed(raw, |c| c.family = "Meier".into());
    assert_eq!(text.lines().filter(|l| l.starts_with("FN:")).count(), 1, "a 3.0 card has one FN");
}

/// Every single field changed in cards of several programs: one line of each single property, the untouched lines byte for byte.
#[test]
fn look_42_one_field_at_a_time() {
    type Edit = fn(&mut azcontacts_core::contact::Contact);
    let edits: [(&str, Edit); 9] = [
        ("N", |c| c.given = "Neu".into()),
        ("ORG", |c| c.org = "Neu".into()),
        ("ORG", |c| c.department = "Neu".into()),
        ("TITLE", |c| c.title = "Neu".into()),
        ("NICKNAME", |c| c.nickname = "Neu".into()),
        ("BDAY", |c| c.birthday = azcontacts_core::contact::Birthday::parse("01.02.1990")),
        ("NOTE", |c| c.notes = "Neu".into()),
        ("TEL", |c| c.phones.push(azcontacts_core::contact::Labeled::new("home", "+49 9"))),
        ("EMAIL", |c| c.emails.clear()),
    ];
    let cards = [
        ("plain", "N:Weber;Ann;;;\r\nFN:Ann Weber\r\nORG:Werft;Bau\r\nTITLE:Chef\r\nNICKNAME:A\r\nBDAY:19870314\r\nNOTE:n\r\nTEL;TYPE=CELL:1\r\nEMAIL;TYPE=HOME:a@example.org\r\nX-ODD;P=\"a;b\":kept\r\n  folded"),
        ("empty lines", "N:;;;;\r\nFN:Werft\r\nORG:\r\nTITLE:\r\nNICKNAME:\r\nBDAY:\r\nNOTE:\r\nTEL;TYPE=CELL:\r\nEMAIL:\r\nX-ODD:kept"),
    ];
    let mut twice = Vec::new();
    for (what, lines) in cards {
        let raw = format!("BEGIN:VCARD\r\nVERSION:4.0\r\nUID:1\r\n{lines}\r\nEND:VCARD\r\n");
        for (name, change) in edits {
            let text = renamed(&raw, change);
            let of = |t: &str, name: &str| -> Vec<String> { t.replace("\r\n ", "\u{1}").lines().filter(|l| l.split([':', ';']).next() == Some(name)).map(str::to_string).collect() };
            for other in ["N", "FN", "ORG", "TITLE", "NICKNAME", "BDAY", "NOTE", "TEL", "EMAIL", "X-ODD"] {
                if other != name && !(name == "N" && other == "FN") && of(&text, other) != of(&raw, other) {
                    twice.push(format!("{what}: {name} changed, and {other} is {:?}", of(&text, other)));
                }
            }
            if matches!(name, "N" | "BDAY") && of(&text, name).len() != 1 {
                twice.push(format!("{what}: {name} is {:?}", of(&text, name)));
            }
            if name == "N" && of(&text, "FN").len() != 1 {
                twice.push(format!("{what}: FN is {:?}", of(&text, "FN")));
            }
        }
    }
    assert!(twice.is_empty(), "{twice:#?}");
}

// ---- one person, one device, and a post that is slow ----

/// A generator of numbers, the same for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % below as u64).unwrap()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Pass,
    Before,
    After,
    /// The person does something while the request runs.
    During,
}

type During = Box<dyn Fn() + Send + Sync>;

/// What becomes of the writes, one after the other; reads always pass.
struct Post {
    server: Arc<Fake>,
    plan: Mutex<Vec<What>>,
    during: Mutex<Option<During>>,
    log: Mutex<Vec<String>>,
}

impl Http for Post {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        if !matches!(request.method, "PUT" | "DELETE") {
            return self.server.send(request);
        }
        let what = self.plan.lock().unwrap().pop().unwrap_or(What::Pass);
        let name = String::from_utf8_lossy(&request.body).lines().find(|l| l.starts_with("FN:") || l.starts_with("SUMMARY:")).unwrap_or_default().to_string();
        self.log.lock().unwrap().push(format!("    {} {name} {what:?}", request.method));
        match what {
            What::Pass => self.server.send(request),
            What::Before => Err(NetError::Offline("no".into())),
            What::After => {
                self.server.send(request)?;
                Err(NetError::Timeout)
            }
            What::During => {
                let answer = self.server.send(request);
                if let Some(act) = self.during.lock().unwrap().take() {
                    act();
                }
                answer
            }
        }
    }
}

/// What the person wants: the name, the lines, and whether it is there at all.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wish {
    name: String,
    lines: BTreeSet<String>,
    there: bool,
}

const NAMES: [&str; 4] = ["N0", "N1", "N2", "N3"];

fn put_words(kind: Kind, text: &str, wish: &Wish) -> String {
    let (name, many, end) = if kind == Kind::Contacts { ("FN:", "TEL:", "END:VCARD") } else { ("SUMMARY:", "COMMENT:", "END:VEVENT") };
    let mut out = String::new();
    for line in text.split_inclusive("\r\n") {
        if line.starts_with(name) {
            out.push_str(&format!("{name}{}\r\n", wish.name));
        } else if line.starts_with(many) {
        } else if line.starts_with(end) {
            for l in &wish.lines {
                out.push_str(&format!("{many}{l}\r\n"));
            }
            out.push_str(line);
        } else {
            out.push_str(line);
        }
    }
    out
}

fn words_of(kind: Kind, text: &str) -> (String, BTreeSet<String>) {
    let (name, many) = if kind == Kind::Contacts { ("FN:", "TEL:") } else { ("SUMMARY:", "COMMENT:") };
    (text.lines().find_map(|l| l.strip_prefix(name)).unwrap_or_default().to_string(), text.lines().filter_map(|l| l.strip_prefix(many)).map(str::to_string).collect())
}

/// One thing a person does; the id of the entry can be a new one after an Undo that came too late.
fn act(dice: &mut Dice, kind: Kind, shelf: &Shelf, book: &Url, id: &mut String, wish: &mut Wish) -> String {
    let what = dice.roll(7);
    if !wish.there {
        // Undo, as the app does it (libs/dav-ui, Change::Restore)
        wish.there = true;
        shelf.undelete(id).unwrap();
        let undone = shelf.read(id).unwrap();
        if undone.is_none() {
            let uid = format!("u-{id}");
            let text = if kind == Kind::Contacts { card(&uid, "FN:x") } else { event("DTSTART:20260601T090000Z\r\nSUMMARY:x").replace("UID:e1", &format!("UID:{uid}")) };
            *id = shelf.add(book, &put_words(kind, &text, wish)).unwrap();
        }
        return format!("undo (still here: {})", undone.is_some());
    }
    match what {
        0..=3 => wish.name = NAMES[dice.roll(NAMES.len())].to_string(),
        4 => {
            wish.lines.insert(format!("{}", dice.roll(4)));
        }
        5 => {
            wish.lines.remove(&format!("{}", dice.roll(4)));
        }
        _ => {
            wish.there = false;
            shelf.delete(id).unwrap();
            return "delete".into();
        }
    }
    let now = wish.clone();
    if let Err(e) = shelf.change(id, |t| Ok(put_words(kind, t, &now))) {
        wish.name = format!("gone here while the person wanted it ({e})");
    }
    format!("{} {:?}", wish.name, wish.lines)
}

/// One game; `Err` says what is wrong in the end.
fn lone(seed: u64, ways: &Ways, kind: Kind, allowed: &[What]) -> Result<(), String> {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", ways.clone()));
    let book = server.collection(kind, "book");
    let post = Arc::new(Post { server: server.clone(), plan: Mutex::default(), during: Mutex::default(), log: Mutex::default() });
    let a = Dev::new(post.clone(), &book, kind);
    let mut dice = Dice(seed * 7919 + 13);
    let state = Arc::new(Mutex::new((String::new(), Wish { name: "N0".into(), lines: BTreeSet::new(), there: true })));
    {
        let mut s = state.lock().unwrap();
        let text = if kind == Kind::Contacts { card("u1", "FN:N0") } else { event("DTSTART:20260601T090000Z\r\nSUMMARY:N0") };
        s.0 = a.shelf.add(&book, &text).unwrap();
    }
    for _ in 0..18 {
        if dice.roll(2) == 0 {
            let mut s = state.lock().unwrap();
            let (id, wish) = &mut *s;
            let said = act(&mut dice, kind, &a.shelf, &book, id, wish);
            post.log.lock().unwrap().push(format!("  person: {said}"));
        } else {
            *post.plan.lock().unwrap() = (0..dice.roll(4)).map(|_| allowed[dice.roll(allowed.len())]).collect();
            let (shelf, at, both, sub, log) = (a.shelf.clone(), book.clone(), state.clone(), dice.roll(1_000_000) as u64 + 1, post.clone());
            *post.during.lock().unwrap() = Some(Box::new(move || {
                let mut s = both.lock().unwrap();
                let (id, wish) = &mut *s;
                let said = act(&mut Dice(sub * 31 + 7), kind, &shelf, &at, id, wish);
                log.log.lock().unwrap().push(format!("    meanwhile the person: {said}"));
            }));
            let (report, r) = a.sync();
            post.plan.lock().unwrap().clear();
            post.during.lock().unwrap().take();
            post.log.lock().unwrap().push(format!("  sync {} sent {} received {} removed {} back {} both {}", if r.is_ok() { "ok" } else { "err" }, report.sent, report.received, report.removed, report.came_back.len(), report.kept_both.len()));
        }
    }
    a.sync().1.map_err(|e| e.to_string())?;
    for _ in 0..4 {
        a.sync().1.map_err(|e| format!("the last syncs: {e}"))?;
    }
    let wish = state.lock().unwrap().1.clone();
    let there: Vec<(String, BTreeSet<String>)> = server.entries(&book).values().map(|t| words_of(kind, t)).collect();
    let here: Vec<(String, BTreeSet<String>)> = a.texts().values().map(|t| words_of(kind, t)).collect();
    let wanted: Vec<(String, BTreeSet<String>)> = if wish.there { vec![(wish.name.clone(), wish.lines.clone())] } else { Vec::new() };
    if there == wanted && here == wanted {
        return Ok(());
    }
    let class = match (wanted.len(), there.len()) {
        (1, 0) => "LOST",
        (_, n) if n > 1 => "DOUBLED",
        (0, 1) => "CAME BACK",
        _ if there != here => "NOT THE SAME HERE AND THERE",
        _ if there[0].0 != wanted[0].0 => "WRONG NAME",
        _ => "WRONG LINES",
    };
    Err(format!("{class}: wanted {wanted:?}, here {here:?}, server {there:?}\n{}", post.log.lock().unwrap().join("\n")))
}

fn games(allowed: &[What], ways: &[(&str, Ways)], seeds: u64) -> Vec<String> {
    let mut wrong = Vec::new();
    for (what, ways) in ways {
        for kind in [Kind::Contacts, Kind::Events] {
            wrong.extend((1..=seeds).filter_map(|seed| lone(seed, ways, kind, allowed).err().map(|why| format!("{what} {kind:?} seed {seed}: {why}"))));
        }
    }
    // the shortest story first
    wrong.sort_by_key(String::len);
    wrong
}

fn servers() -> Vec<(&'static str, Ways)> {
    let usual = Ways::default();
    vec![
        ("usual", usual.clone()),
        ("no tag on PUT", Ways { tag_on_put: false, ..usual.clone() }),
        ("no sync, no multiget", Ways { sync: false, multiget: false, ..usual.clone() }),
        ("weak tags", Ways { weak: true, ..usual }),
    ]
}

/// One person at one device: what is there in the end is what the person did last. Lost answers, and edits, reverts, deletions and
/// Undo at every moment, also while a request runs.
#[test]
fn look_50_one_person_gets_what_was_wished() {
    let wrong = games(&[What::Pass, What::Before, What::After, What::During], &servers(), 40);
    assert!(wrong.is_empty(), "{} games: {}", wrong.len(), wrong[0]);
}

// ---- the author's game ----

/// What `play` lets pass: an entry counts as deleted for good also when the deletion was taken back at once.
#[test]
fn look_60_merge_sent_with_nothing_sent_is_merge() {
    let base = card("u1", "FN:Ann\r\nTEL:1");
    let (mine, theirs) = (base.replace("FN:Ann", "FN:Anna"), base.replace("TEL:1", "TEL:2"));
    assert_eq!(merge(Some(&base), &mine, &theirs), merge_sent(Some(&base), &[], &mine, &theirs));
    // an old request is no excuse for somebody else's other words
    let other = base.replace("FN:Ann", "FN:Annette");
    assert_eq!(merge_sent(Some(&base), &[base.replace("FN:Ann", "FN:Bea")], &mine, &other), Merged::Conflict);
    let _ = Item::made_here(&Url::parse("https://dav.example.org/a.vcf").unwrap(), "x");
    let _ = id_of(&Url::parse("https://dav.example.org/a.vcf").unwrap());
}

/// Two people, two devices, one entry: one changes only the name, the other one only the lines. There is no conflict in that, so
/// there is one entry in the end, with the last word of each.
fn pair(seed: u64, ways: &Ways, kind: Kind, allowed: &[What]) -> Result<(), String> {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", ways.clone()));
    let book = server.collection(kind, "book");
    let text = if kind == Kind::Contacts { card("u1", "FN:N0") } else { event("DTSTART:20260601T090000Z\r\nSUMMARY:N0") };
    server.write(&book, if kind == Kind::Contacts { "1.vcf" } else { "1.ics" }, Some(&text));
    let id = id_of(&book.entry(if kind == Kind::Contacts { "1.vcf" } else { "1.ics" }));
    let posts: Vec<Arc<Post>> = (0..2)
        .map(|_| Arc::new(Post { server: server.clone(), plan: Mutex::default(), during: Mutex::default(), log: Mutex::default() }))
        .collect();
    let devices: Vec<Dev> = posts.iter().map(|p| Dev::new(p.clone(), &book, kind)).collect();
    for d in &devices {
        d.sync().1.unwrap();
    }
    let wish = Arc::new(Mutex::new((String::from("N0"), BTreeSet::<String>::new())));
    let says = move |who: usize, dice: &mut Dice, shelf: &Shelf, wish: &Mutex<(String, BTreeSet<String>)>| -> String {
        let mut w = wish.lock().unwrap();
        if who == 0 {
            w.0 = NAMES[dice.roll(NAMES.len())].to_string();
        } else {
            let line = dice.roll(4).to_string();
            if !w.1.remove(&line) {
                w.1.insert(line);
            }
        }
        let (name, lines) = w.clone();
        let change = |t: &str| {
            let (name_there, lines_there) = words_of(kind, t);
            let new = if who == 0 { Wish { name: name.clone(), lines: lines_there, there: true } } else { Wish { name: name_there, lines: lines.clone(), there: true } };
            put_words(kind, t, &new)
        };
        match shelf.change(&id, |t| Ok(change(t))) {
            Ok(_) => format!("person {who}: {name} {lines:?}"),
            Err(e) => format!("person {who}: GONE ({e})"),
        }
    };
    let mut dice = Dice(seed * 104_729 + 7);
    let mut log = Vec::new();
    for _ in 0..30 {
        let who = dice.roll(2);
        if dice.roll(2) == 0 {
            log.push(says(who, &mut dice, &devices[who].shelf, &wish));
        } else {
            *posts[who].plan.lock().unwrap() = (0..dice.roll(4)).map(|_| allowed[dice.roll(allowed.len())]).collect();
            let (shelf, both, sub, says, own) = (devices[who].shelf.clone(), wish.clone(), dice.roll(1_000_000) as u64 + 1, says.clone(), posts[who].clone());
            *posts[who].during.lock().unwrap() = Some(Box::new(move || {
                let said = says(who, &mut Dice(sub * 31 + 7), &shelf, &both);
                own.log.lock().unwrap().push(format!("    meanwhile {said}"));
            }));
            let (report, r) = devices[who].sync();
            posts[who].plan.lock().unwrap().clear();
            posts[who].during.lock().unwrap().take();
            log.append(&mut posts[who].log.lock().unwrap());
            log.push(format!("  sync of {who} {} sent {} received {} both {}", if r.is_ok() { "ok" } else { "err" }, report.sent, report.received, report.kept_both.len()));
        }
    }
    for _ in 0..4 {
        for d in &devices {
            d.sync().1.map_err(|e| format!("the last syncs: {e}"))?;
        }
    }
    let wanted = vec![wish.lock().unwrap().clone()];
    let of = |all: Vec<String>| -> Vec<(String, BTreeSet<String>)> { all.iter().map(|t| words_of(kind, t)).collect() };
    let there = of(server.entries(&book).into_values().collect());
    let here: Vec<Vec<(String, BTreeSet<String>)>> = devices.iter().map(|d| of(d.texts().into_values().collect())).collect();
    if there == wanted && here.iter().all(|h| *h == wanted) {
        return Ok(());
    }
    let class = if there.len() > 1 { "DOUBLED" } else if there.is_empty() { "LOST" } else { "A CHANGE IS LOST" };
    Err(format!("{class}: wanted {wanted:?}, server {there:?}, here {here:?}\n{}", log.join("\n")))
}

#[test]
fn look_54_two_people_who_change_different_things() {
    let mut wrong = Vec::new();
    for (what, ways) in servers() {
        for kind in [Kind::Contacts, Kind::Events] {
            let game = |seed: u64| pair(seed, &ways, kind, &[What::Pass, What::Before, What::After, What::During]).err();
            wrong.extend((1..=40).filter_map(|seed| game(seed).map(|why| format!("{what} {kind:?} seed {seed}: {why}"))));
        }
    }
    wrong.sort_by_key(String::len);
    assert!(wrong.is_empty(), "{} games: {}", wrong.len(), wrong[0]);
}

/// Tea -> Coffee (arrived, the answer lost), somebody else adds a comment, back to Tea before the next sync.
#[test]
fn look_55_a_title_taken_back_while_somebody_else_added_a_comment() {
    let mut wrong = Vec::new();
    for kind in [Kind::Contacts, Kind::Events] {
        let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
        let book = server.collection(kind, "book");
        let (name, base, end) = match kind {
            Kind::Contacts => ("1.vcf", card("u1", "FN:Tea"), "END:VCARD"),
            Kind::Events => ("1.ics", event("DTSTART:20260601T090000Z\r\nSUMMARY:Tea"), "END:VEVENT"),
        };
        server.write(&book, name, Some(&base));
        let a = Dev::new(server.clone(), &book, kind);
        a.sync().1.unwrap();
        let id = a.only();
        a.set(&id, ":Tea", ":Coffee");
        server.fail(&LOST_THIRD);
        assert!(a.sync().1.is_err());
        server.heal();
        let there = server.entries(&book).into_values().next().unwrap();
        assert!(there.contains(":Coffee"), "it arrived");
        server.write(&book, name, Some(&there.replace(end, &format!("NOTE:by somebody else\r\n{end}"))));
        a.set(&id, ":Coffee", ":Tea");
        let (_, r) = a.sync();
        r.unwrap();
        a.sync().1.unwrap();
        if !lines(server.entries(&book).values()).iter().all(|l| l.contains(":Tea") && l.contains("somebody")) {
            wrong.push(kind);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The largest text of a stranger: a series from the year 2 in a zone of its own with as many rules as there may be, beside many
/// others. It is read in a moment, and a zone with more rules than any has is none.
#[test]
fn a_series_since_the_year_2_in_a_zone_of_many_rules() {
    let zone = |rules: usize| -> String {
        let one = |n: usize| format!("BEGIN:STANDARD\r\nDTSTART:{:04}0101T000000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0100\r\nRRULE:FREQ=YEARLY\r\nEND:STANDARD\r\n", 1600 + n);
        format!("BEGIN:VTIMEZONE\r\nTZID:Our office\r\n{}END:VTIMEZONE\r\n", (0..rules).map(one).collect::<String>())
    };
    let series = |n: usize| format!("BEGIN:VEVENT\r\nUID:e{n}\r\nDTSTART;TZID=Our office:00020101T233000\r\nRRULE:FREQ=DAILY\r\nSUMMARY:X\r\nEND:VEVENT\r\n");
    for rules in [9, 5_000] {
        let raw = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}{}END:VCALENDAR\r\n", zone(rules), (0..3_000).map(series).collect::<String>());
        let begin = azul_storage::testing::Worked::new();
        let shown = view(&raw, BERLIN, d(12, 31)).unwrap().len();
        assert!(shown > 0 && shown <= 60_000, "{shown}");
        assert!(begin.elapsed().as_secs() < 60, "{rules} rules: {:?}", begin.elapsed());
    }
}
