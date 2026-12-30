//! What the independent review of 21 December 2026 found, each case as a test (landing/dav-core-8454361233.md): an answer that is
//! lost and a person who goes on, servers that answer oddly, texts other programs write.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use azul_pim::rrule::{RepeatEnd, Rule};
use azul_storage::testing::TempDir;
use chrono::{NaiveDate, NaiveTime};
use chrono_tz::Tz;

use crate::{
    client::{Client, Kind, Login},
    event::{edit, view, Editor, Shown, Which},
    fake::{Fake, Fault, Ways},
    http::{Http, NetError, Request, Response},
    shelf::{id_of, Shelf},
    sync::{sync, Options, Report, SyncError},
    url::Url,
};

type Hook = Box<dyn Fn(&Request, &Fake) -> Result<Response, NetError> + Send + Sync>;

/// The server in memory with something between it and the device.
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
    http: Arc<dyn Http>,
    shelf: Shelf,
    client: Client,
    at: Url,
}

impl Dev {
    fn new(http: Arc<dyn Http>, at: &Url, kind: Kind) -> Dev {
        let dir = TempDir::new("dav-review");
        let login = Login { user: "me".into(), password: "pw".into() };
        Dev { shelf: Shelf::new(dir.path(), "c1", kind), client: Client::new(http.clone(), Some(login), vec!["dav.example.org".into(), "*.example.org".into()]), at: at.clone(), _dir: dir, http }
    }

    fn sync(&self) -> (Report, Result<(), SyncError>) {
        sync(&self.client, &self.shelf, &self.at, &Options { retry_refused: false, copy_title: &title, stop: &no })
    }

    fn texts(&self) -> BTreeMap<String, String> {
        self.shelf.load().unwrap().items.into_iter().filter_map(|(id, i)| Some((id, i.text()?.to_string()))).collect()
    }

    fn names(&self) -> Vec<String> {
        names(self.texts().values())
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

fn names<'a>(texts: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut all: Vec<String> = texts.filter_map(|t| t.lines().find(|l| l.starts_with("FN:") || l.starts_with("SUMMARY:")).map(str::to_string)).collect();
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

// ---- the answer to a write is lost, and the person goes on ----

#[test]
fn case_01_a_change_taken_back_after_a_lost_answer() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let a = Dev::new(server.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.texts().into_keys().next().unwrap();
    a.set(&id, "FN:Ann", "FN:Bea");
    server.fail(&LOST_THIRD);
    let (_, r) = a.sync();
    assert!(r.is_err());
    server.heal();
    a.set(&id, "FN:Bea", "FN:Ann"); // the person takes it back
    let (_, r) = a.sync();
    r.unwrap();
    a.sync().1.unwrap();
    assert_eq!(a.names(), vec!["FN:Ann"]);
    assert_eq!(names(server.entries(&book).values()), vec!["FN:Ann"]);
}

#[test]
fn case_02_a_change_taken_back_while_it_is_sent() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let id = id_of(&book.entry("1.vcf"));
    let shelf: Arc<Mutex<Option<Shelf>>> = Arc::default();
    let (inside, which, armed) = (shelf.clone(), id.clone(), Arc::new(AtomicBool::new(false)));
    let arm = armed.clone();
    let http = Between {
        server: server.clone(),
        hook: Box::new(move |request, server| {
            let answer = server.send(request);
            if request.method == "PUT" && arm.swap(false, Ordering::SeqCst) {
                let shelf = inside.lock().unwrap().clone().unwrap();
                shelf.change(&which, |t| Ok(t.replace("FN:Bea", "FN:Ann"))).unwrap();
            }
            answer
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    *shelf.lock().unwrap() = Some(a.shelf.clone());
    a.sync().1.unwrap();
    a.set(&id, "FN:Ann", "FN:Bea");
    armed.store(true, Ordering::SeqCst);
    a.sync().1.unwrap();
    a.sync().1.unwrap();
    assert_eq!(a.names(), vec!["FN:Ann"]);
    assert_eq!(names(server.entries(&book).values()), vec!["FN:Ann"]);
}

/// The request never got there, and the person took the change back: nothing waits, nothing is sent.
#[test]
fn a_change_that_never_arrived_and_was_taken_back_is_over() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let a = Dev::new(server.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.texts().into_keys().next().unwrap();
    a.set(&id, "FN:Ann", "FN:Bea");
    server.fail(&[Fault::None, Fault::None, Fault::Before]);
    assert!(a.sync().1.is_err());
    server.heal();
    assert_eq!(names(server.entries(&book).values()), ["FN:Ann"], "it did not arrive");
    a.set(&id, "FN:Bea", "FN:Ann");
    let (report, r) = a.sync();
    r.unwrap();
    assert_eq!((report.waiting, report.sent, report.kept_both.len()), (0, 0, 0));
    assert_eq!((a.names(), names(server.entries(&book).values())), (vec!["FN:Ann".to_string()], vec!["FN:Ann".to_string()]));
}

#[test]
fn case_03_a_deletion_taken_back_after_a_lost_answer() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let a = Dev::new(server.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.texts().into_keys().next().unwrap();
    a.shelf.delete(&id).unwrap();
    server.fail(&LOST_THIRD);
    let (_, r) = a.sync();
    assert!(r.is_err());
    server.heal();
    assert!(a.shelf.undelete(&id).unwrap(), "Undo says it worked");
    assert_eq!(a.names(), vec!["FN:Ann"], "and the contact is shown again");
    let (_, r) = a.sync();
    r.unwrap();
    assert_eq!(a.names(), vec!["FN:Ann"]);
}

#[test]
fn case_04_a_contact_changed_again_after_a_lost_answer() {
    let mut there = Vec::new();
    for new in [false, true] {
        let (server, book) = fake(Ways::default());
        let a = Dev::new(server.clone(), &book, Kind::Contacts);
        let id = if new {
            a.shelf.add(&book, &card("u1", "FN:Bea")).unwrap()
        } else {
            server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
            a.sync().1.unwrap();
            let id = a.texts().into_keys().next().unwrap();
            a.set(&id, "FN:Ann", "FN:Bea");
            id
        };
        server.fail(&LOST_THIRD);
        assert!(a.sync().1.is_err());
        server.heal();
        a.set(&id, "FN:Bea", "FN:Cleo");
        let (_, r) = a.sync();
        r.unwrap();
        a.sync().1.unwrap();
        there.push(names(server.entries(&book).values()).len());
    }
    assert_eq!(there, vec![1, 1]);
}

#[test]
fn case_05_an_event_moved_twice_with_a_lost_answer_between() {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
    let cal = server.collection(Kind::Events, "home");
    let event = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20261221T090000Z\r\nDTEND:20261221T100000Z\r\nSUMMARY:Tea\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    server.write(&cal, "1.ics", Some(event));
    let a = Dev::new(server.clone(), &cal, Kind::Events);
    a.sync().1.unwrap();
    let id = a.texts().into_keys().next().unwrap();
    a.set(&id, "T100000Z", "T103000Z");
    server.fail(&LOST_THIRD);
    assert!(a.sync().1.is_err());
    server.heal();
    a.set(&id, "T103000Z", "T110000Z");
    a.sync().1.unwrap();
    assert_eq!(server.entries(&cal).len(), 1);
}

/// iCloud and others write a phone's types in their own way.
#[test]
fn case_06_a_server_that_writes_types_its_own_way_and_a_lost_answer() {
    let (server, book) = fake(Ways { tag_on_put: false, ..Ways::default() });
    let lose = Arc::new(AtomicBool::new(false));
    let armed = lose.clone();
    let http = Between {
        server: server.clone(),
        hook: Box::new(move |request, server| {
            let mut request = request.clone();
            if request.method == "PUT" {
                request.body = String::from_utf8(request.body).unwrap().replace("TEL;TYPE=CELL:", "TEL;type=CELL;type=VOICE;type=pref:").into_bytes();
                let answer = server.send(&request);
                if armed.swap(false, Ordering::SeqCst) {
                    return Err(NetError::Timeout);
                }
                return answer;
            }
            server.send(&request)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.shelf.add(&book, &card("u1", "FN:Ann\r\nTEL;TYPE=CELL:1")).unwrap();
    lose.store(true, Ordering::SeqCst);
    assert!(a.sync().1.is_err());
    let (_, r) = a.sync();
    r.unwrap();
    a.sync().1.unwrap();
    assert_eq!(server.entries(&book).len(), 1);
}

// ---- the server ----

/// The collection gets another address and the old one leads there, with the same tokens.
#[test]
fn case_07_a_collection_that_moved() {
    let mut right = true;
    for waits in [false, true] {
        let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
        let new = server.collection(Kind::Contacts, "new");
        let old = Url::parse("https://dav.example.org/dav/card/me/old/").unwrap();
        let moved = Arc::new(AtomicBool::new(false));
        let is_moved = moved.clone();
        let http = Between {
            server: server.clone(),
            hook: Box::new(move |request, server| {
                if !request.url.path().contains("/me/old/") {
                    return server.send(request);
                }
                let there = request.url.to_string().replace("/me/old/", "/me/new/");
                if is_moved.load(Ordering::SeqCst) {
                    return Ok(Response { status: 301, headers: vec![("Location".into(), there)], body: Vec::new() });
                }
                let mut request = request.clone();
                request.url = Url::parse(&there).unwrap();
                request.body = String::from_utf8(request.body).unwrap().replace("/me/old/", "/me/new/").into_bytes();
                let mut answer = server.send(&request)?;
                answer.body = String::from_utf8(answer.body).unwrap().replace("/me/new/", "/me/old/").into_bytes();
                Ok(answer)
            }),
        };
        let a = Dev::new(Arc::new(http), &old, Kind::Contacts);
        server.write(&new, "1.vcf", Some(&card("u1", "FN:Ann\r\nTEL:1")));
        server.write(&new, "2.vcf", Some(&card("u2", "FN:Ben")));
        a.sync().1.unwrap();
        assert_eq!(a.names(), vec!["FN:Ann", "FN:Ben"]);
        moved.store(true, Ordering::SeqCst);
        let id = a.texts().into_iter().find(|(_, t)| t.contains("FN:Ann")).unwrap().0;
        if waits {
            a.set(&id, "FN:Ann", "FN:Ann\r\nNOTE:mine");
        }
        server.write(&new, "1.vcf", Some(&card("u1", "FN:Anna\r\nTEL:1")));
        let (report, _) = a.sync();
        a.sync().1.unwrap();
        right &= a.names().len() == 2 && report.refused.is_empty();
    }
    assert!(right);
}

/// Nextcloud answers 500 for an entry its own parser stumbles over.
#[test]
fn case_08_one_entry_the_server_cannot_read_out() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "bad.vcf", Some(&card("u1", "FN:Bad")));
    server.write(&book, "good.vcf", Some(&card("u2", "FN:Good")));
    let http = Between {
        server: server.clone(),
        hook: Box::new(|request, server| {
            let multiget = request.method == "REPORT" && String::from_utf8_lossy(&request.body).contains("bad.vcf");
            if multiget || (request.method == "GET" && request.url.path().ends_with("/bad.vcf")) {
                return Ok(Response { status: 500, ..Response::default() });
            }
            server.send(request)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.shelf.add(&book, &card("u3", "FN:Mine")).unwrap();
    for _ in 0..3 {
        let _ = a.sync();
    }
    assert!(names(server.entries(&book).values()).contains(&"FN:Mine".to_string()), "what was made here goes there");
    assert!(a.names().contains(&"FN:Good".to_string()));
}

#[test]
fn case_09_one_file_here_that_cannot_be_read() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    server.write(&book, "2.vcf", Some(&card("u2", "FN:Ben")));
    let a = Dev::new(server.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = id_of(&book.entry("1.vcf"));
    std::fs::write(a.shelf.dir().join("items").join(format!("{id}.json")), "{\"href\":").unwrap();
    a.shelf.add(&book, &card("u3", "FN:Mine")).unwrap();
    server.write(&book, "4.vcf", Some(&card("u4", "FN:Dora")));
    for _ in 0..3 {
        let _ = a.sync();
    }
    assert!(names(server.entries(&book).values()).contains(&"FN:Mine".to_string()), "what was made here goes there");
    // Nobody changed Ann on the server: only a comparison of all brings her back.
    assert_eq!(a.names(), ["FN:Ann", "FN:Ben", "FN:Dora", "FN:Mine"]);
    assert_eq!(std::fs::read_dir(a.shelf.dir().join("broken")).unwrap().count(), 1, "the file is kept beside the others");
}

/// A file a newer version of the program wrote (the app was set back to an older one): it stays as it is, and the others go on.
#[test]
fn a_file_of_a_newer_program_is_left_alone_and_holds_up_nobody() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    server.write(&book, "2.vcf", Some(&card("u2", "FN:Ben")));
    let a = Dev::new(server.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let file = a.shelf.dir().join("items").join(format!("{}.json", id_of(&book.entry("1.vcf"))));
    let newer = r#"{"version":99,"href":"https://dav.example.org/x.vcf","what":["nobody knows yet"]}"#;
    std::fs::write(&file, newer).unwrap();
    a.shelf.add(&book, &card("u3", "FN:Mine")).unwrap();
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Anna")));
    server.write(&book, "4.vcf", Some(&card("u4", "FN:Dora")));
    for _ in 0..2 {
        let (report, r) = a.sync();
        r.unwrap();
        assert!(report.unusable > 0, "it is said that one cannot be read");
    }
    assert_eq!(a.names(), ["FN:Ben", "FN:Dora", "FN:Mine"]);
    assert_eq!(names(server.entries(&book).values()), ["FN:Anna", "FN:Ben", "FN:Dora", "FN:Mine"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
    server.write(&book, "1.vcf", None);
    a.sync().1.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), newer, "deleted there: the newer program sees to it");
}

/// The answer to a multiget names one address as there and as gone, as Stalwart's sync answer does.
#[test]
fn case_10_there_and_gone_in_one_multiget() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let http = Between {
        server: server.clone(),
        hook: Box::new(|request, server| {
            let mut answer = server.send(request)?;
            if String::from_utf8_lossy(&request.body).contains("multiget") {
                let gone = "<d:response><d:href>/dav/card/me/book/1.vcf</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response></d:multistatus>";
                answer.body = String::from_utf8(answer.body).unwrap().replace("</d:multistatus>", gone).into_bytes();
            }
            Ok(answer)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.sync().1.unwrap();
    a.sync().1.unwrap();
    assert_eq!(a.names(), vec!["FN:Ann"]);
}

/// An entry named without an entity tag, or with a status that is no "gone".
#[test]
fn case_11_an_entry_named_without_a_tag_or_with_an_error() {
    for (what, sync) in [("no tag", true), ("no tag", false), ("503", true), ("503", false)] {
        let (server, book) = fake(Ways { sync, ..Ways::default() });
        server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
        server.write(&book, "2.vcf", Some(&card("u2", "FN:Ben")));
        let odd = Arc::new(AtomicBool::new(false));
        let is_odd = odd.clone();
        let http = Between {
            server: server.clone(),
            hook: Box::new(move |request, server| {
                let mut answer = server.send(request)?;
                let body = String::from_utf8_lossy(&request.body).into_owned();
                let lists = (request.method == "PROPFIND" && request.headers.iter().any(|(n, v)| *n == "Depth" && v == "1")) || body.contains("sync-collection");
                if is_odd.load(Ordering::SeqCst) && lists {
                    let text = String::from_utf8(answer.body).unwrap();
                    let at = text.find("<d:response><d:href>/dav/card/me/book/1.vcf");
                    answer.body = match at {
                        None => text.into_bytes(),
                        Some(at) => {
                            let end = at + text[at..].find("</d:response>").unwrap() + "</d:response>".len();
                            let new = if what == "503" {
                                "<d:response><d:href>/dav/card/me/book/1.vcf</d:href><d:status>HTTP/1.1 503 Service Unavailable</d:status></d:response>"
                            } else {
                                "<d:response><d:href>/dav/card/me/book/1.vcf</d:href><d:propstat><d:prop><d:getetag/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response>"
                            };
                            format!("{}{new}{}", &text[..at], &text[end..]).into_bytes()
                        }
                    };
                }
                Ok(answer)
            }),
        };
        let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
        a.sync().1.unwrap();
        assert_eq!(a.names().len(), 2);
        odd.store(true, Ordering::SeqCst);
        server.write(&book, "1.vcf", Some(&card("u1", "FN:Anna")));
        a.sync().1.unwrap();
        assert_eq!(a.names().len(), 2, "{what} sync {sync}: named is there");
        odd.store(false, Ordering::SeqCst);
        a.sync().1.unwrap();
        assert_eq!(a.names(), vec!["FN:Anna", "FN:Ben"], "{what} sync {sync}: the change arrives");
    }
}

/// The server takes a new entry (201, no tag) and shows it a moment later (iCloud), or never.
#[test]
fn case_12_a_new_entry_that_is_not_there_yet_when_it_is_read_back() {
    for keeps in [true, false] {
        let (server, book) = fake(Ways { tag_on_put: false, ..Ways::default() });
        let late = Arc::new(AtomicUsize::new(0));
        let n = late.clone();
        let http = Between {
            server: server.clone(),
            hook: Box::new(move |request, server| {
                if request.method == "PUT" {
                    n.store(1, Ordering::SeqCst);
                    if !keeps {
                        return Ok(Response { status: 201, ..Response::default() });
                    }
                }
                let reads = request.method == "GET" || String::from_utf8_lossy(&request.body).contains("multiget");
                if reads && n.swap(0, Ordering::SeqCst) == 1 {
                    let gone = "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>HREF</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response></d:multistatus>";
                    let body = String::from_utf8_lossy(&request.body).into_owned();
                    let href = body.split("<d:href>").nth(1).and_then(|t| t.split("</d:href>").next()).unwrap_or_default().to_string();
                    return Ok(Response { status: 207, headers: Vec::new(), body: gone.replace("HREF", &href).into_bytes() });
                }
                server.send(request)
            }),
        };
        let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
        a.shelf.add(&book, &card("u1", "FN:Ann")).unwrap();
        let _ = a.sync();
        assert_eq!(a.names(), vec!["FN:Ann"], "keeps {keeps}: right after it was sent");
        a.sync().1.unwrap();
        assert_eq!(a.names(), vec!["FN:Ann"], "keeps {keeps}");
    }
}

/// The check of the author's game: a copy made by one device out of its own lost answer.
#[test]
fn case_13_does_the_game_see_a_copy_that_one_device_made_of_its_own_change() {
    let mut doubled = 0;
    for seed in 1..=30_u64 {
        let (server, book) = fake(Ways::default());
        let a = Dev::new(server.clone(), &book, Kind::Contacts);
        let mut n = seed * 7919 + 13;
        let mut roll = |below: u64| {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            n % below
        };
        let id = a.shelf.add(&book, &card("u1", "FN:N0")).unwrap();
        for step in 1..40 {
            if roll(2) == 0 {
                a.shelf
                    .change(&id, |t| {
                        let old = t.lines().find(|l| l.starts_with("FN:")).unwrap().to_string();
                        Ok(t.replace(&old, &format!("FN:N{step}")))
                    })
                    .unwrap();
            } else {
                let faults: Vec<Fault> = (0..roll(6)).map(|_| [Fault::None, Fault::None, Fault::Before, Fault::After][usize::try_from(roll(4)).unwrap()]).collect();
                server.fail(&faults);
                let _ = a.sync();
                server.heal();
            }
        }
        a.sync().1.unwrap();
        a.sync().1.unwrap();
        doubled += usize::from(server.entries(&book).len() > 1);
    }
    assert_eq!(doubled, 0);
}

// ---- the texts ----

fn d(m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, day).unwrap()
}

fn t(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).unwrap()
}

fn event(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}

const BERLIN: Tz = Tz::Europe__Berlin;

fn views(raw: &str) -> Vec<Shown> {
    let mut all = view(raw, BERLIN, d(12, 31)).unwrap();
    all.sort_by_key(|s| (s.which.clone(), s.day));
    all
}

fn all_dates(raw: &str) -> Vec<(NaiveDate, NaiveTime)> {
    let mut out = Vec::new();
    for s in views(raw) {
        match &s.repeat {
            Some(rule) => out.extend(rule.dates(s.day, &s.except, d(1, 1), d(12, 31)).into_iter().map(|day| (day, s.start))),
            None => out.push((s.day, s.start)),
        }
    }
    out.sort();
    out
}

fn change(raw: &str, which: &Which, f: impl Fn(&mut Shown)) -> String {
    let before = views(raw).into_iter().find(|s| s.which == *which).unwrap();
    let mut after = before.clone();
    f(&mut after);
    let editor = Editor { zone: BERLIN, now: d(6, 1).and_time(t(8, 0)), me: &[] };
    edit(raw, &before, &after, &editor).unwrap()
}

#[test]
fn case_20_a_birthday_that_gets_its_year() {
    let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:Weber;Ann;;;\r\nFN:Ann Weber\r\nBDAY;X-APPLE-OMIT-YEAR=1604:1604-03-14\r\nEND:VCARD\r\n";
    let mut after = crate::contacts::contact_of("x", raw).unwrap();
    after.birthday = azcontacts_core::contact::Birthday::parse("14.03.1987");
    let text = crate::contacts::edited("x", raw, &after, "20261221T220000Z").unwrap();
    let back = crate::contacts::contact_of("x", &text).unwrap();
    assert_eq!(back.birthday, after.birthday);
}

/// Mondays 20:00 in New York are Tuesdays 02:00 in Berlin; with one extra date.
#[test]
fn case_21_a_series_on_other_days_here_with_an_extra_date() {
    let without = event("DTSTART;TZID=America/New_York:20260601T200000\r\nDURATION:PT1H\r\nSUMMARY:Call\r\nRRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=3");
    let with = without.replace("COUNT=3", "COUNT=3\r\nRDATE;TZID=America/New_York:20260603T200000");
    let two = t(2, 0);
    assert_eq!(all_dates(&with), vec![(d(6, 2), two), (d(6, 4), two), (d(6, 9), two), (d(6, 16), two)]);
}

/// The same series over two years ago: no date of it is between `from` and `to`.
#[test]
fn case_22_an_old_series_on_other_days_here() {
    let raw = event("DTSTART;TZID=America/New_York:20230605T200000\r\nDURATION:PT1H\r\nSUMMARY:Call\r\nRRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=3");
    let all = views(&raw);
    let old = |day| NaiveDate::from_ymd_opt(2023, 6, day).unwrap();
    let shown: Vec<NaiveDate> = all.iter().flat_map(|s| s.repeat.as_ref().map_or(vec![s.day], |r| r.dates(s.day, &s.except, old(1), old(30)))).collect();
    assert_eq!(shown, vec![old(6), old(13), old(20)], "Tuesdays 02:00 here");
}

#[test]
fn case_23_a_series_ended_before_a_changed_date() {
    let raw = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART;TZID=Europe/Berlin:20260601T090000\r\nDTEND;TZID=Europe/Berlin:20260601T100000\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:S\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:e1\r\nRECURRENCE-ID;TZID=Europe/Berlin:20260622T090000\r\nDTSTART;TZID=Europe/Berlin:20260622T110000\r\nDTEND;TZID=Europe/Berlin:20260622T120000\r\nSUMMARY:S\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let text = change(raw, &Which::Whole, |s| s.repeat = Some(Rule { end: RepeatEnd::Until(d(6, 8)), ..s.repeat.clone().unwrap() }));
    assert_eq!(all_dates(&text), vec![(d(6, 1), t(9, 0)), (d(6, 8), t(9, 0))]);
}

#[test]
fn case_24_a_series_with_its_hour_in_the_rule_is_moved() {
    let raw = event("DTSTART;TZID=Europe/Berlin:20260601T090000\r\nDTEND;TZID=Europe/Berlin:20260601T100000\r\nRRULE:FREQ=WEEKLY;COUNT=3;BYHOUR=9;BYMINUTE=0\r\nSUMMARY:S");
    assert_eq!(all_dates(&raw).len(), 3);
    let text = change(&raw, &Which::Whole, |s| {
        s.start = t(10, 0);
        s.end = t(11, 0);
    });
    assert_eq!(all_dates(&text).len(), 3);
}

#[test]
fn case_25_a_trip_between_two_zones_gets_hours() {
    let raw = event("DTSTART;TZID=Europe/Berlin:20260612T180000\r\nDTEND;TZID=America/New_York:20260614T200000\r\nSUMMARY:Trip");
    let text = change(&raw, &Which::Whole, |s| {
        s.all_day = false;
        s.last_day = s.day;
        s.start = t(18, 0);
        s.end = t(19, 0);
    });
    let back = views(&text).remove(0);
    assert_eq!((back.start, back.end), (t(18, 0), t(19, 0)));
}

/// Nextcloud's new contact has an empty address and phone; other programs do not escape a comma.
#[test]
fn case_26_an_address_taken_out_of_a_card_with_an_empty_one() {
    let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:Weber;Ann;;;\r\nFN:Ann Weber\r\nADR;TYPE=HOME:;;;;;;\r\nADR;TYPE=WORK:;;Weg 1, Hof;Berlin;;10115;Germany\r\nTEL;TYPE=HOME,VOICE:\r\nTEL;TYPE=CELL:+49 1\r\nEND:VCARD\r\n";
    let before = crate::contacts::contact_of("x", raw).unwrap();
    let mut gone = before.clone();
    gone.addresses.retain(|a| a.street.is_empty());
    let text = crate::contacts::edited("x", raw, &gone, "20261221T220000Z").unwrap();
    let mut moved = before.clone();
    for a in moved.addresses.iter_mut().filter(|a| !a.street.is_empty()) {
        a.street = "Weg 2".into();
    }
    let changed = crate::contacts::edited("x", raw, &moved, "20261221T220000Z").unwrap();
    assert!(!text.contains("Weg 1"), "taken out");
    assert!(changed.contains("Weg 2") && !changed.contains("Weg 1"), "changed");
}

#[test]
fn case_27_two_events_in_one_entry_and_a_period() {
    let two = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20260601T090000Z\r\nSUMMARY:One\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:e2\r\nDTSTART:20260602T090000Z\r\nSUMMARY:Two\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let titles: Vec<String> = views(two).into_iter().map(|s| s.title).collect();
    let period = event("DTSTART;TZID=Europe/Berlin:20260601T090000\r\nDURATION:PT1H\r\nSUMMARY:P\r\nRDATE;VALUE=PERIOD:20260610T120000Z/PT1H");
    assert_eq!(titles.len(), 2);
    assert_eq!(all_dates(&period).len(), 2);
}

#[test]
fn case_30_a_password_in_a_debug_text() {
    let question = crate::discover::Question { address: "ann@example.org".into(), password: "s3cret-word".into(), ..Default::default() };
    let said = format!("{question:?}");
    assert!(!said.contains("s3cret-word"));
}

/// iCloud moves an account from host to host; the account's hosts are a pattern for that.
#[test]
fn case_40_an_account_that_moved_to_another_host_with_the_same_paths() {
    let server = Arc::new(Fake::new("p2.example.org", "me", "pw", Ways::default()));
    let new = server.collection(Kind::Contacts, "book");
    let old = Url::parse("https://p1.example.org/dav/card/me/book/").unwrap();
    let moved = Arc::new(AtomicBool::new(false));
    let is_moved = moved.clone();
    let http = Between {
        server: server.clone(),
        hook: Box::new(move |request, server| {
            if request.url.host() == "p2.example.org" {
                return server.send(request);
            }
            let there = request.url.to_string().replace("p1.", "p2.");
            if is_moved.load(Ordering::SeqCst) {
                return Ok(Response { status: 301, headers: vec![("Location".into(), there)], body: Vec::new() });
            }
            let mut request = request.clone();
            request.url = Url::parse(&there).unwrap();
            server.send(&request)
        }),
    };
    let mut a = Dev::new(Arc::new(http), &old, Kind::Contacts);
    a.client = Client::new(a_http(&a), Some(Login { user: "me".into(), password: "pw".into() }), vec!["*.example.org".into()]);
    server.write(&new, "1.vcf", Some(&card("u1", "FN:Ann")));
    server.write(&new, "2.vcf", Some(&card("u2", "FN:Ben")));
    a.sync().1.unwrap();
    moved.store(true, Ordering::SeqCst);
    server.write(&new, "1.vcf", Some(&card("u1", "FN:Anna")));
    a.sync().1.unwrap();
    let changed = a.names();
    server.write(&new, "1.vcf", None);
    a.sync().1.unwrap();
    let deleted = a.names();
    let id = a.texts().into_iter().find(|(_, t)| t.contains("FN:Ben")).unwrap().0;
    a.set(&id, "FN:Ben", "FN:Benno");
    let (report, _) = a.sync();
    assert_eq!(report.sent, 1, "a change here goes to where the book is now");
    assert_eq!((changed, deleted), (vec!["FN:Anna".to_string(), "FN:Ben".into()], vec!["FN:Ben".to_string()]));
}

fn a_http(a: &Dev) -> Arc<dyn Http> {
    a.http.clone()
}

/// The person edits, deletes and takes back while the request is on its way.
#[test]
fn case_41_edits_while_a_request_is_on_its_way() {
    type Act = fn(&Shelf, &str);
    let cases: [(&str, bool, Act, &[&str]); 4] = [
        ("edited to a third name", false, |s, id| drop(s.change(id, |t| Ok(t.replace("FN:Bea", "FN:Cleo"))).unwrap()), &["FN:Cleo"]),
        ("deleted", false, |s, id| s.delete(id).unwrap(), &[]),
        ("the deletion taken back", true, |s, id| assert!(s.undelete(id).unwrap()), &["FN:Bea"]),
        ("another field", false, |s, id| drop(s.change(id, |t| Ok(t.replace("END:VCARD", "NOTE:n\r\nEND:VCARD"))).unwrap()), &["FN:Bea"]),
    ];
    for (what, delete, act, wanted) in cases {
        let (server, book) = fake(Ways::default());
        server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
        let id = id_of(&book.entry("1.vcf"));
        let shelf: Arc<Mutex<Option<Shelf>>> = Arc::default();
        let armed = Arc::new(AtomicBool::new(false));
        let (inside, which, arm) = (shelf.clone(), id.clone(), armed.clone());
        let http = Between {
            server: server.clone(),
            hook: Box::new(move |request, server| {
                let answer = server.send(request);
                if matches!(request.method, "PUT" | "DELETE") && arm.swap(false, Ordering::SeqCst) {
                    act(inside.lock().unwrap().as_ref().unwrap(), &which);
                }
                answer
            }),
        };
        let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
        *shelf.lock().unwrap() = Some(a.shelf.clone());
        a.sync().1.unwrap();
        a.set(&id, "FN:Ann", "FN:Bea");
        if delete {
            a.shelf.delete(&id).unwrap();
        }
        armed.store(true, Ordering::SeqCst);
        a.sync().1.unwrap();
        a.sync().1.unwrap();
        assert_eq!(names(server.entries(&book).values()), wanted, "{what}");
        assert_eq!(a.names(), wanted, "{what}");
    }
}

/// A sync answer that says all is gone while the list still has it.
#[test]
fn case_42_a_server_that_says_all_is_gone() {
    let (server, book) = fake(Ways::default());
    for n in 0..12 {
        server.write(&book, &format!("{n}.vcf"), Some(&card(&format!("u{n}"), &format!("FN:P{n}"))));
    }
    let odd = Arc::new(AtomicBool::new(false));
    let is_odd = odd.clone();
    let http = Between {
        server: server.clone(),
        hook: Box::new(move |request, server| {
            if is_odd.load(Ordering::SeqCst) && String::from_utf8_lossy(&request.body).contains("sync-collection") {
                let gone: String = (0..12).map(|n| format!("<d:response><d:href>/dav/card/me/book/{n}.vcf</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>")).collect();
                let body = format!("<d:multistatus xmlns:d=\"DAV:\">{gone}<d:sync-token>t99</d:sync-token></d:multistatus>");
                return Ok(Response { status: 207, headers: Vec::new(), body: body.into_bytes() });
            }
            server.send(request)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.sync().1.unwrap();
    odd.store(true, Ordering::SeqCst);
    a.sync().1.unwrap();
    assert_eq!(a.names().len(), 12);
}

/// As r11, with a change that waits here.
#[test]
fn case_43_an_entry_listed_without_a_tag_while_a_change_waits() {
    let (server, book) = fake(Ways { sync: false, ..Ways::default() });
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    let odd = Arc::new(AtomicBool::new(false));
    let is_odd = odd.clone();
    let http = Between {
        server: server.clone(),
        hook: Box::new(move |request, server| {
            let mut answer = server.send(request)?;
            if is_odd.load(Ordering::SeqCst) && request.headers.iter().any(|(n, v)| *n == "Depth" && v == "1") {
                let text = String::from_utf8(answer.body).unwrap();
                let at = text.find("<d:getetag>").unwrap();
                let end = at + text[at..].find("</d:getetag>").unwrap() + "</d:getetag>".len();
                answer.body = format!("{}{}", &text[..at], &text[end..]).into_bytes();
            }
            Ok(answer)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.texts().into_keys().next().unwrap();
    server.write(&book, "2.vcf", Some(&card("u2", "FN:Ben")));
    a.set(&id, "FN:Ann", "FN:Anna");
    odd.store(true, Ordering::SeqCst);
    let _ = a.sync();
    assert_eq!(names(server.entries(&book).values()), vec!["FN:Anna", "FN:Ben"]);
}

/// A person with two jobs: the app shows one of them.
#[test]
fn case_44_a_second_job_the_app_does_not_show() {
    let raw = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:1\r\nN:Weber;Ann;;;\r\nFN:Ann Weber\r\nORG;PREF=1:Werft\r\nTITLE;PREF=1:Boss\r\nORG;PREF=2:Verein\r\nTITLE;PREF=2:Kassenwart\r\nEND:VCARD\r\n";
    let mut after = crate::contacts::contact_of("x", raw).unwrap();
    after.title = "Vorstand".into();
    let text = crate::contacts::edited("x", raw, &after, "20261221T220000Z").unwrap();
    assert!(text.contains("Boss"), "the job nobody touched");
}

#[test]
fn case_45_parts_of_a_name_and_a_company_nobody_touched() {
    let raw = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:1\r\nN:Weber;Ann;Maria,Luise;;;Müller;IV\r\nFN:Ann Weber\r\nORG:Werft;Bau;Lack\r\nEND:VCARD\r\n";
    let mut after = crate::contacts::contact_of("x", raw).unwrap();
    after.family = "Meier".into();
    after.org = "Werft Nord".into();
    let text = crate::contacts::edited("x", raw, &after, "20261221T220000Z").unwrap();
    assert!(text.contains("N:Meier;Ann;Maria,Luise;;;Müller;IV\r\n"));
    assert!(text.contains("ORG:Werft Nord;Bau;Lack\r\n"));
}

/// Three addresses, one empty and one with a comma that is not escaped: the last two are what the app shows.
#[test]
fn case_46_one_of_three_addresses_taken_out_or_changed() {
    let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:Weber;Ann;;;\r\nFN:Ann Weber\r\nADR;TYPE=HOME:;;;;;;\r\nADR;TYPE=WORK:;;Weg 1, Hof;Berlin;;10115;Germany\r\nADR;TYPE=HOME:;;Gasse 7;Bonn;;53111;Germany\r\nEND:VCARD\r\n";
    let before = crate::contacts::contact_of("x", raw).unwrap();
    let mut gone = before.clone();
    gone.addresses.retain(|a| a.street != "Weg 1, Hof");
    let taken = crate::contacts::edited("x", raw, &gone, "20261221T220000Z").unwrap();
    let mut moved = before.clone();
    for a in moved.addresses.iter_mut().filter(|a| a.street == "Weg 1, Hof") {
        a.street = "Weg 2".into();
    }
    let changed = crate::contacts::edited("x", raw, &moved, "20261221T220000Z").unwrap();
    assert!(!taken.contains("Weg 1") && !changed.contains("Weg 1") && changed.contains("Weg 2"));
}

/// An open series on other days here, seen on a day two years back.
#[test]
fn case_47_the_past_of_an_open_series_on_other_days_here() {
    let raw = event("DTSTART;TZID=America/New_York:20230605T200000\r\nDURATION:PT1H\r\nSUMMARY:Call\r\nRRULE:FREQ=WEEKLY;BYDAY=MO");
    let first = views(&raw).iter().map(|s| s.day).min().unwrap();
    assert_eq!(first, NaiveDate::from_ymd_opt(2023, 6, 6).unwrap());
}

/// The app's form moves the end with the start: the length that is shown stays (apps/calendar/src/editor_ui.rs).
#[test]
fn case_50_a_party_past_midnight_begins_an_hour_earlier() {
    let raw = event("DTSTART;TZID=Europe/Berlin:20260615T220000\r\nDTEND;TZID=Europe/Berlin:20260616T020000\r\nSUMMARY:Party");
    let (mut e, handle) = crate::calendar::events_of("9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3", "item", &raw, BERLIN, d(6, 1)).unwrap().remove(0);
    let length = e.end - e.start;
    e.start = t(21, 0);
    e.end = e.start + length;
    let editor = Editor { zone: BERLIN, now: d(6, 1).and_time(t(8, 0)), me: &[] };
    let text = crate::calendar::edited(&raw, &handle, &e, d(6, 1), &editor).unwrap();
    assert!(text.contains("DTSTART;TZID=Europe/Berlin:20260615T210000"), "{text}");
    assert!(text.contains("DTEND;TZID=Europe/Berlin:20260616T010000"), "four hours, as before: {text}");
}

/// The phone shows the reminder and marks it as seen; the person sets another time here.
#[test]
fn case_51_a_reminder_changed_here_and_seen_there() {
    let raw = event("DTSTART:20260615T090000Z\r\nDTEND:20260615T100000Z\r\nSUMMARY:Tea\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Tea\r\nTRIGGER:-PT15M\r\nEND:VALARM");
    let mine = change(&raw, &Which::Whole, |s| s.reminder = Some(60));
    let theirs = raw.replace("TRIGGER:-PT15M", "TRIGGER:-PT15M\r\nACKNOWLEDGED:20260601T120000Z");
    let crate::merge::Merged::Both(text) = crate::merge::merge(Some(&raw), &mine, &theirs) else { panic!() };
    assert_eq!((text.matches("BEGIN:VALARM").count(), views(&text)[0].reminder), (1, Some(60)));
}

/// An entry of a shared calendar the server names and does not hand out (403), beside others.
#[test]
fn case_52_one_entry_the_server_does_not_hand_out() {
    let (server, book) = fake(Ways { multiget: false, ..Ways::default() });
    server.write(&book, "hidden.vcf", Some(&card("u1", "FN:Hidden")));
    server.write(&book, "good.vcf", Some(&card("u2", "FN:Good")));
    let http = Between {
        server: server.clone(),
        hook: Box::new(|request, server| {
            if request.method == "GET" && request.url.path().ends_with("/hidden.vcf") {
                return Ok(Response { status: 403, ..Response::default() });
            }
            server.send(request)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.shelf.add(&book, &card("u3", "FN:Mine")).unwrap();
    let (_, r) = a.sync();
    assert!(r.is_ok());
}

/// The same undo for a date of a calendar entry, by the app's own way: delete, Undo.
#[test]
fn case_53_the_undo_of_the_app_after_a_lost_answer() {
    let (server, book) = fake(Ways::default());
    let text = card("u1", "FN:Ann");
    server.write(&book, "1.vcf", Some(&text));
    let a = Dev::new(server.clone(), &book, Kind::Contacts);
    a.sync().1.unwrap();
    let id = a.texts().into_keys().next().unwrap();
    assert!(a.shelf.delete_seen(&id, &text).unwrap());
    server.fail(&LOST_THIRD);
    assert!(a.sync().1.is_err());
    server.heal();
    // libs/dav-ui, Change::Restore
    a.shelf.undelete(&id).unwrap();
    let now = a.shelf.read(&id).unwrap().unwrap().text().unwrap().to_string();
    a.shelf.save(&book, &id, &now, &text, &title).unwrap();
    a.sync().1.unwrap();
    assert_eq!(a.names(), vec!["FN:Ann"]);
}

// ---- hostile texts ----

/// One event somebody else wrote (a shared calendar, an invitation the server puts in).
#[test]
fn case_60_a_length_with_too_many_parts() {
    let raw = event(&format!("DTSTART:20260601T090000Z\r\nDURATION:-P{}\r\nSUMMARY:X", "999999999W".repeat(16_000)));
    let seen = std::panic::catch_unwind(|| view(&raw, BERLIN, d(12, 31)).map(|v| v.len()));
    assert!(seen.is_ok());
}

#[test]
fn case_61_a_series_with_very_many_left_out_dates() {
    for n in [1_000_u32, 4_000] {
        let left: Vec<String> = (0..n).map(|i| format!("EXDATE;TZID=America/New_York:2{:03}0101T{:02}{:02}00", i % 900 + 100, i % 24, i / 24 % 60)).collect();
        let raw = event(&format!("DTSTART;TZID=America/New_York:20260101T090000\r\nDURATION:PT1H\r\nSUMMARY:X\r\nRRULE:FREQ=DAILY\r\n{}", left.join("\r\n")));
        let begin = azul_storage::testing::Worked::new();
        // The series, and one by one the days on which only New York or only Berlin has changed its clocks:
        // 8 to 28 March and 25 to 31 October 2026.
        assert_eq!(views(&raw).len(), 1 + 21 + 7);
        assert!(begin.elapsed().as_secs() < 5, "{n} left out dates take {:?}", begin.elapsed());
    }
}

/// The server says nothing about one of the entries it was asked for, once.
#[test]
fn case_62_an_entry_the_server_forgets_to_hand_out_once() {
    let (server, book) = fake(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    server.write(&book, "2.vcf", Some(&card("u2", "FN:Ben")));
    let once = AtomicBool::new(true);
    let http = Between {
        server: server.clone(),
        hook: Box::new(move |request, server| {
            let mut request = request.clone();
            let body = String::from_utf8_lossy(&request.body).into_owned();
            if body.contains("multiget") && once.swap(false, Ordering::SeqCst) {
                request.body = body.replace("<d:href>/dav/card/me/book/1.vcf</d:href>", "").into_bytes();
            }
            server.send(&request)
        }),
    };
    let a = Dev::new(Arc::new(http), &book, Kind::Contacts);
    a.sync().1.unwrap();
    a.sync().1.unwrap();
    assert_eq!(a.names(), vec!["FN:Ann", "FN:Ben"]);
}
