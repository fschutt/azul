use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use azul_pim::content_line::ContentLine;
use azul_storage::testing::TempDir;

use super::{sync, Options, Report, SyncError};
use crate::{
    client::{Client, DavError, Kind, Login},
    doc::Doc,
    fake::{Fake, Fault, Ways},
    http::Http,
    merge::same,
    shelf::{id_of, Item, Refusal, Shelf},
    url::Url,
};

fn go() -> bool {
    false
}

fn title(t: &str) -> String {
    format!("{t} (mine)")
}

fn options(retry_refused: bool) -> Options<'static> {
    Options { retry_refused, copy_title: &title, stop: &go }
}

/// A device: its own folder, the same account.
pub(crate) struct Device {
    _dir: TempDir,
    pub(crate) shelf: Shelf,
    client: Client,
    at: Url,
}

impl Device {
    fn new(server: &Arc<Fake>, at: &Url, kind: Kind) -> Device {
        let login = Login { user: server.user.clone(), password: server.password.clone() };
        Device::over(server.clone(), login, at, kind)
    }

    pub(crate) fn over(http: Arc<dyn Http>, login: Login, at: &Url, kind: Kind) -> Device {
        let dir = TempDir::new("dav-sync");
        Device {
            shelf: Shelf::new(dir.path(), "c1", kind),
            client: Client::new(http, Some(login), vec![at.host().to_string()]),
            at: at.clone(),
            _dir: dir,
        }
    }

    fn sync(&self) -> (Report, Result<(), SyncError>) {
        sync(&self.client, &self.shelf, &self.at, &options(false))
    }

    pub(crate) fn synced(&self) -> Report {
        let (report, result) = self.sync();
        result.unwrap();
        report
    }

    /// What is shown: the texts by id.
    pub(crate) fn texts(&self) -> BTreeMap<String, String> {
        self.shelf.load().unwrap().items.into_iter().filter_map(|(id, i)| Some((id, i.text()?.to_string()))).collect()
    }

    pub(crate) fn only(&self) -> (String, String) {
        let all = self.texts();
        assert_eq!(all.len(), 1, "{all:?}");
        all.into_iter().next().unwrap()
    }

    pub(crate) fn set(&self, id: &str, from: &str, to: &str) {
        self.shelf.change(id, |t| { assert!(t.contains(from), "{from} in {t}"); Ok(t.replace(from, to)) }).unwrap();
    }
}

fn card(uid: &str, lines: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\n{lines}\r\nEND:VCARD\r\n")
}

fn setup(ways: Ways) -> (Arc<Fake>, Url, Device) {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", ways));
    let book = server.collection(Kind::Contacts, "book");
    let device = Device::new(&server, &book, Kind::Contacts);
    (server, book, device)
}

/// Every way a server does it.
fn all_ways() -> Vec<Ways> {
    let usual = Ways::default();
    vec![
        usual.clone(),
        Ways { sync: false, ..usual.clone() },
        Ways { multiget: false, ..usual.clone() },
        Ways { tag_on_put: false, ..usual.clone() },
        Ways { rewrites: true, ..usual.clone() },
        Ways { page: 2, ..usual.clone() },
        Ways { weak: true, ..usual.clone() },
        Ways { names_twice: true, ..usual.clone() },
        Ways { sync: false, multiget: false, tag_on_put: false, rewrites: true, one_uid: false, page: 3, weak: false, names_twice: false },
    ]
}

#[test]
fn entries_come_change_and_go_with_every_kind_of_server() {
    for ways in all_ways() {
        let (server, book, a) = setup(ways.clone());
        for n in 0..5 {
            server.write(&book, &format!("{n}.vcf"), Some(&card(&format!("u{n}"), &format!("FN:P{n}"))));
        }
        let report = a.synced();
        assert_eq!((report.received, a.texts().len()), (5, 5), "{ways:?}");
        // nothing new: nothing is fetched again
        let _ = server.requests();
        assert_eq!(a.synced().received, 0, "{ways:?}");
        let asked = server.requests();
        assert!(asked.len() <= 3 && asked.iter().all(|r| !r.contains(".vcf")), "{ways:?}: {asked:?}");
        server.write(&book, "0.vcf", Some(&card("u0", "FN:New")));
        server.write(&book, "1.vcf", None);
        let report = a.synced();
        assert_eq!((report.received, report.removed, a.texts().len()), (1, 1, 4), "{ways:?}");
        assert!(a.texts().values().any(|t| t.contains("FN:New")));
    }
}

#[test]
fn what_is_made_changed_and_deleted_here_goes_there() {
    for ways in all_ways() {
        let (server, book, a) = setup(ways.clone());
        let b = Device::new(&server, &book, Kind::Contacts);
        let id = a.shelf.add(&book, &card("n1", "FN:Ann\r\nTEL;TYPE=CELL,VOICE:1\r\nX-KEEP;A=b:c")).unwrap();
        assert_eq!(a.synced().sent, 1, "{ways:?}");
        assert_eq!(b.synced().received, 1, "{ways:?}");
        assert_eq!(a.only().0, id);
        assert!(same(&a.only().1, &b.only().1), "{ways:?}");
        b.set(&id, "FN:Ann", "FN:Anna");
        assert_eq!(b.synced().sent, 1, "{ways:?}");
        assert_eq!(a.synced().received, 1, "{ways:?}");
        assert!(a.only().1.contains("FN:Anna") && a.only().1.contains("X-KEEP;A=b:c"), "{ways:?}");
        a.shelf.delete(&id).unwrap();
        assert!(a.texts().is_empty(), "gone at once here");
        a.synced();
        assert!(server.entries(&book).is_empty(), "{ways:?}");
        assert_eq!(b.synced().removed, 1, "{ways:?}");
        for d in [&a, &b] {
            let report = d.synced();
            assert_eq!((report.sent, report.received, report.waiting), (0, 0, 0), "{ways:?}");
            assert!(d.shelf.load().unwrap().items.is_empty(), "no file is left: {ways:?}");
        }
    }
}

#[test]
fn offline_changes_wait_and_survive_a_restart() {
    let (server, book, a) = setup(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    a.synced();
    let id = a.only().0;
    a.set(&id, "FN:Ann", "FN:Anna");
    a.shelf.add(&book, &card("u2", "FN:Ben")).unwrap();
    server.fail(&[Fault::Before]);
    let (report, result) = a.sync();
    assert!(matches!(result, Err(SyncError::Dav(DavError::Net(_)))), "{result:?}");
    assert_eq!(report.waiting, 2);
    // a new start of the program reads the same folder
    let again = Shelf::new(a.shelf.dir().parent().unwrap(), "c1", Kind::Contacts);
    assert_eq!(again.waiting().unwrap(), (2, 0));
    let (report, result) = sync(&a.client, &again, &book, &options(false));
    result.unwrap();
    assert_eq!((report.sent, report.waiting), (2, 0));
    assert_eq!(server.entries(&book).len(), 2);
}

#[test]
fn an_answer_that_is_lost_makes_no_second_entry_and_loses_no_change() {
    for ways in all_ways() {
        let (server, book, a) = setup(ways.clone());
        let id = a.shelf.add(&book, &card("n1", "FN:Ann\r\nTEL;TYPE=CELL,VOICE:1")).unwrap();
        // every request in turn is done and its answer lost
        for lost in 0..6 {
            let mut faults = vec![Fault::None; lost];
            faults.push(Fault::After);
            server.fail(&faults);
            let _ = a.sync();
            server.heal();
        }
        let report = a.synced();
        assert_eq!(server.entries(&book).len(), 1, "{ways:?}");
        assert_eq!((a.only().0, report.waiting), (id.clone(), 0), "{ways:?}");
        for lost in 0..6 {
            let old = format!("FN:{}", if lost == 0 { "Ann".into() } else { format!("Ann{}", lost - 1) });
            a.set(&id, &old, &format!("FN:Ann{lost}"));
            let mut faults = vec![Fault::None; lost];
            faults.push(Fault::After);
            server.fail(&faults);
            let _ = a.sync();
            server.heal();
            let report = a.synced();
            assert!(report.kept_both.is_empty() && a.texts().len() == 1, "{ways:?} {lost}: {report:?}");
            assert!(server.entries(&book).values().all(|t| t.contains(&format!("FN:Ann{lost}\r\n"))), "{ways:?} {lost}");
        }
        // sent, the answer lost, deleted before the next sync
        let id2 = a.shelf.add(&book, &card("n2", "FN:Ben")).unwrap();
        a.shelf.delete(&id).unwrap();
        server.fail(&[Fault::None, Fault::None, Fault::None, Fault::After, Fault::After, Fault::After]);
        let _ = a.sync();
        server.heal();
        a.shelf.delete(&id2).unwrap();
        let report = a.synced();
        // A server that wrote it in its own way: nobody can tell that from another person's change, and a
        // change wins over a deletion. It is here again, and said.
        let back = usize::from(ways.rewrites);
        assert_eq!((server.entries(&book).len(), report.came_back.len()), (back, back), "{ways:?}: {:?}", server.entries(&book));
    }
}

#[test]
fn changes_of_different_fields_become_one_entry() {
    for ways in all_ways() {
        let (server, book, a) = setup(ways.clone());
        let b = Device::new(&server, &book, Kind::Contacts);
        let id = a.shelf.add(&book, &card("n1", "FN:Ann\r\nNOTE:x\r\nTEL:1")).unwrap();
        a.synced();
        b.synced();
        a.set(&id, "FN:Ann", "FN:Anna");
        b.set(&id, "TEL:1", "TEL:1\r\nTEL:2");
        a.synced();
        let report = b.synced();
        assert!(report.kept_both.is_empty(), "{ways:?}");
        a.synced();
        for d in [&a, &b] {
            let text = d.only().1;
            assert!(text.contains("FN:Anna") && text.contains("TEL:2") && text.contains("TEL:1\r\n"), "{ways:?}: {text}");
        }
    }
}

#[test]
fn the_same_field_changed_on_both_sides_keeps_both_once() {
    for ways in all_ways() {
        let (server, book, a) = setup(ways.clone());
        let b = Device::new(&server, &book, Kind::Contacts);
        let id = a.shelf.add(&book, &card("n1", "FN:Ann\r\nX-KEEP:1")).unwrap();
        a.synced();
        b.synced();
        a.set(&id, "FN:Ann", "FN:Anna A");
        b.set(&id, "FN:Ann", "FN:Anna B");
        a.synced();
        let report = b.synced();
        assert_eq!(report.kept_both.len(), 1, "{ways:?}: {report:?}");
        assert_eq!(report.kept_both[0].0, id);
        for _ in 0..2 {
            a.synced();
            b.synced();
        }
        for d in [&a, &b] {
            let texts: Vec<String> = d.texts().into_values().collect();
            assert_eq!(texts.len(), 2, "{ways:?}: {texts:?}");
            for name in ["FN:Anna A", "FN:Anna B"] {
                assert_eq!(texts.iter().filter(|t| t.contains(name)).count(), 1, "{ways:?} {name}");
            }
            assert!(texts.iter().all(|t| t.contains("X-KEEP:1")));
        }
        assert_eq!(server.entries(&book).len(), 2, "{ways:?}");
    }
}

#[test]
fn a_change_wins_over_a_deletion_on_both_sides() {
    for ways in all_ways() {
        let (server, book, a) = setup(ways.clone());
        let b = Device::new(&server, &book, Kind::Contacts);
        let one = a.shelf.add(&book, &card("n1", "FN:Ann")).unwrap();
        let two = a.shelf.add(&book, &card("n2", "FN:Ben")).unwrap();
        a.synced();
        b.synced();
        a.shelf.delete(&one).unwrap();
        a.set(&two, "FN:Ben", "FN:Benno");
        b.set(&one, "FN:Ann", "FN:Anna");
        b.shelf.delete(&two).unwrap();
        b.synced();
        let report = a.synced();
        assert_eq!(report.came_back.len(), 2, "{ways:?}: {report:?}");
        b.synced();
        for d in [&a, &b] {
            let texts: Vec<String> = d.texts().into_values().collect();
            assert_eq!(texts.len(), 2, "{ways:?}: {texts:?}");
            assert!(texts.iter().any(|t| t.contains("FN:Anna")) && texts.iter().any(|t| t.contains("FN:Benno")), "{ways:?}");
        }
    }
}

#[test]
fn the_same_event_taken_in_on_two_devices_is_one() {
    let (server, book, a) = setup(Ways::default());
    let b = Device::new(&server, &book, Kind::Contacts);
    a.shelf.add(&book, &card("same", "FN:Ann\r\nTEL:1")).unwrap();
    b.shelf.add(&book, &card("same", "FN:Ann\r\nTEL:2")).unwrap();
    a.synced();
    let report = b.synced();
    assert!(report.kept_both.is_empty() && report.refused.is_empty(), "{report:?}");
    a.synced();
    b.synced();
    for d in [&a, &b] {
        let text = d.only().1;
        assert!(text.contains("TEL:1") && text.contains("TEL:2"), "{text}");
    }
    // with another name it is kept beside
    let c = Device::new(&server, &book, Kind::Contacts);
    c.shelf.add(&book, &card("same", "FN:Somebody")).unwrap();
    let report = c.synced();
    assert_eq!(report.kept_both.len(), 1);
    assert_eq!(server.entries(&book).len(), 2);
    // deleted here and taken in again before the server heard of it
    a.synced();
    let id = a.texts().into_iter().find(|(_, t)| t.contains("FN:Ann")).unwrap().0;
    a.shelf.delete(&id).unwrap();
    a.shelf.add(&book, &card("same", "FN:Ann again")).unwrap();
    a.synced();
    a.synced();
    let names: Vec<String> = server.entries(&book).into_values().collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().any(|t| t.contains("FN:Ann again")), "{names:?}");
}

#[test]
fn a_collection_that_takes_no_changes_keeps_them_here() {
    let (server, book, a) = setup(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    server.write(&book, "2.vcf", Some(&card("u2", "FN:Ben")));
    a.synced();
    server.set_read_only(&book, true);
    let ids: Vec<String> = a.texts().into_keys().collect();
    a.shelf.change(&ids[0], |t| Ok(t.replace("END:VCARD", "NOTE:mine\r\nEND:VCARD"))).unwrap();
    a.shelf.delete(&ids[1]).unwrap();
    let report = a.synced();
    assert_eq!((report.refused.len(), report.about.as_ref().unwrap().writable), (2, false));
    assert_eq!(a.texts().len(), 2, "what the server does not let go of is shown");
    let item = a.shelf.read(&ids[0]).unwrap().unwrap();
    assert_eq!(item.refused, Some(Refusal::ReadOnly));
    assert!(item.text().unwrap().contains("NOTE:mine"));
    // it is not tried again by itself; when the person asks, it is
    server.set_read_only(&book, false);
    assert_eq!(a.synced().sent, 0);
    let (report, result) = sync(&a.client, &a.shelf, &book, &options(true));
    result.unwrap();
    assert_eq!((report.sent, server.entries(&book).len()), (2, 1));
    // or dropped
    server.set_read_only(&book, true);
    a.shelf.change(&ids[0], |t| Ok(t.replace("NOTE:mine", "NOTE:other"))).unwrap();
    a.synced();
    a.shelf.discard(&ids[0]).unwrap();
    assert!(a.only().1.contains("NOTE:mine"));
    assert_eq!(a.shelf.waiting().unwrap(), (0, 0));
}

#[test]
fn a_forgotten_token_compares_all_and_loses_nothing() {
    let (server, book, a) = setup(Ways::default());
    for n in 0..4 {
        server.write(&book, &format!("{n}.vcf"), Some(&card(&format!("u{n}"), &format!("FN:P{n}"))));
    }
    a.synced();
    let id = a.texts().into_iter().find(|(_, t)| t.contains("FN:P3")).unwrap().0;
    a.set(&id, "FN:P3", "FN:Mine");
    server.write(&book, "0.vcf", None);
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Q1")));
    server.forget_tokens();
    let report = a.synced();
    assert_eq!((report.received, report.removed, report.sent), (1, 1, 1), "{report:?}");
    assert_eq!(server.entries(&book).len(), 3);
}

#[test]
fn an_entry_deleted_and_made_again_between_two_syncs_stays() {
    for names_twice in [false, true] {
        let (server, book, a) = setup(Ways { names_twice, ..Ways::default() });
        server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
        a.synced();
        server.write(&book, "1.vcf", None);
        server.write(&book, "1.vcf", Some(&card("u1", "FN:Anna")));
        a.synced();
        assert!(a.only().1.contains("FN:Anna"));
    }
}

#[test]
fn a_book_that_moved_on_its_server_is_the_same_book() {
    for ways in all_ways() {
        let (server, book, a) = setup(ways.clone());
        for n in 0..3 {
            server.write(&book, &format!("{n}.vcf"), Some(&card(&format!("u{n}"), &format!("FN:P{n}"))));
        }
        // the device knows the book by its old address, before and after the move
        let old = book.join("/old/card/me/book/").unwrap();
        let moved = |text: &str| text.replace("/dav/card", "/old/card");
        a.synced();
        for (id, item) in a.shelf.load().unwrap().items {
            let url = Url::parse(&moved(&item.href)).unwrap();
            a.shelf.update(&id_of(&url), |_| Ok(Some(Item { href: url.to_string(), ..item }))).unwrap();
            a.shelf.update(&id, |_| Ok(None)).unwrap();
        }
        let a = Device { at: old.clone(), ..a };
        let id = |n: usize| id_of(&old.entry(&format!("{n}.vcf")));
        server.write(&book, "0.vcf", Some(&card("u0", "FN:New")));
        a.set(&id(1), "FN:P1", "FN:Mine");
        a.shelf.delete(&id(2)).unwrap();
        a.shelf.add(&old, &card("u9", "FN:Added")).unwrap();
        a.synced();
        a.synced();
        let names = |all: Vec<String>| -> Vec<String> {
            let mut names: Vec<String> = all.iter().map(|t| t.lines().find(|l| l.starts_with("FN:")).unwrap().to_string()).collect();
            names.sort();
            names
        };
        let here = names(a.texts().into_values().collect());
        assert_eq!(here, ["FN:Added", "FN:Mine", "FN:New"], "{ways:?}");
        assert_eq!(names(server.entries(&book).into_values().collect()), here, "{ways:?}");
    }
}

#[test]
fn a_book_that_is_gone_takes_nothing_with_it() {
    let (server, book, a) = setup(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    a.synced();
    a.shelf.add(&book, &card("u2", "FN:Ben")).unwrap();
    server.remove_collection(&book);
    let (_, result) = a.sync();
    assert!(matches!(result, Err(SyncError::Dav(DavError::Gone))), "{result:?}");
    assert_eq!(a.texts().len(), 2);
}

#[test]
fn an_edit_between_two_requests_is_not_lost() {
    // The person changes the entry in the moment between two requests: the stop question is asked there.
    let (server, book, a) = setup(Ways::default());
    let id = a.shelf.add(&book, &card("n1", "FN:0")).unwrap();
    let shared = std::sync::Mutex::new(0_usize);
    let edit = || {
        let mut n = shared.lock().unwrap();
        *n += 1;
        if *n < 6 {
            let next = format!("FN:{n}");
            a.shelf.change(&id, |t| Ok(Doc::parse(t).map(|mut d| { d.root_mut("VCARD").unwrap().set(ContentLine::new("FN", &next[3..])); d.to_text() }).unwrap())).unwrap();
        }
        false
    };
    let options = Options { retry_refused: false, copy_title: &title, stop: &edit };
    for _ in 0..4 {
        let (_, result) = sync(&a.client, &a.shelf, &book, &options);
        result.unwrap();
    }
    a.synced();
    assert!(a.only().1.contains("FN:5"), "{}", a.only().1);
    assert!(server.entries(&book).values().all(|t| t.contains("FN:5")) && server.entries(&book).len() == 1);
}

#[test]
fn an_event_changed_on_both_sides_keeps_both_with_another_title() {
    let server = Arc::new(Fake::new("dav.example.org", "me", "pw", Ways::default()));
    let cal = server.collection(Kind::Events, "home");
    let (a, b) = (Device::new(&server, &cal, Kind::Events), Device::new(&server, &cal, Kind::Events));
    let event = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20261221T090000Z\r\nDTEND:20261221T100000Z\r\nSUMMARY:Tea\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let id = a.shelf.add(&cal, event).unwrap();
    a.synced();
    b.synced();
    a.set(&id, "T090000Z", "T080000Z");
    b.set(&id, "T100000Z", "T110000Z");
    a.synced();
    b.synced();
    a.synced();
    let texts: Vec<String> = a.texts().into_values().collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("SUMMARY:Tea\r\n") && t.contains("T080000Z")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("SUMMARY:Tea (mine)") && t.contains("T110000Z")), "{texts:?}");
}

#[test]
fn an_entry_without_text_is_counted_and_does_not_stop_the_others() {
    let (server, book, a) = setup(Ways::default());
    server.write(&book, "bad.vcf", Some(""));
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    server.write(&book, "odd.vcf", Some("BEGIN:VCARD\r\nFN:cut"));
    a.synced();
    assert!(a.texts().values().any(|t| t.contains("FN:Ann")));
    a.synced();
    // the odd one is kept as it is and never written by a merge
    assert_eq!(server.entries(&book)["odd.vcf"], "BEGIN:VCARD\r\nFN:cut");
}

// ---- many devices, many faults ----

/// A server a game is played with.
pub(crate) trait Bed {
    fn book(&self) -> &Url;
    fn kind(&self) -> Kind;
    fn device(&self) -> Device;
    fn fail(&self, faults: &[Fault]);
    fn heal(&self);
    fn entries(&self) -> BTreeMap<String, String>;
    fn requests(&self) -> Vec<String>;
}

/// The server in memory.
struct Memory(Arc<Fake>, Url, Kind);

impl Memory {
    fn new(ways: Ways, kind: Kind) -> Memory {
        let server = Arc::new(Fake::new("dav.example.org", "me", "pw", ways));
        let at = server.collection(kind, "book");
        Memory(server, at, kind)
    }
}

impl Bed for Memory {
    fn book(&self) -> &Url {
        &self.1
    }

    fn kind(&self) -> Kind {
        self.2
    }

    fn device(&self) -> Device {
        Device::new(&self.0, &self.1, self.2)
    }

    fn fail(&self, faults: &[Fault]) {
        self.0.fail(faults);
    }

    fn heal(&self) {
        self.0.heal();
    }

    fn entries(&self) -> BTreeMap<String, String> {
        self.0.entries(&self.1)
    }

    fn requests(&self) -> Vec<String> {
        self.0.requests()
    }
}

/// How many games are played with each kind of server.
const SEEDS: u64 = 40;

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

/// What a game is played with: contacts, or events.
#[derive(Clone, Copy)]
struct Words {
    kind: Kind,
    name: &'static str,
    /// A line of which there may be many: every one that is added must stay.
    many: &'static str,
    end: &'static str,
}

impl Words {
    fn of(kind: Kind) -> Words {
        match kind {
            Kind::Contacts => Words { kind, name: "FN:", many: "TEL:", end: "END:VCARD" },
            Kind::Events => Words { kind, name: "SUMMARY:", many: "COMMENT:", end: "END:VEVENT" },
        }
    }

    fn text(self, n: usize, name: &str) -> String {
        match self.kind {
            Kind::Contacts => card(&format!("uid-{n}"), &format!("FN:{name}\r\nX-BORN:{n}")),
            Kind::Events => format!(
                "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:uid-{n}\r\nDTSTAMP:20260101T000000Z\r\nDTSTART:20261221T090000Z\r\n\
                 DTEND:20261221T100000Z\r\nSUMMARY:{name}\r\nX-BORN:{n}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            ),
        }
    }

    fn born(self, text: &str) -> usize {
        text.lines().find_map(|l| l.strip_prefix("X-BORN:")).and_then(|n| n.trim().parse().ok()).unwrap()
    }

    /// The name; a copy of an event says that it is one.
    fn name(self, text: &str) -> String {
        text.lines().find_map(|l| l.strip_prefix(self.name)).unwrap().trim().trim_end_matches(" (mine)").to_string()
    }
}

/// Devices make, rename, extend and delete entries, sync when they like, and requests fail before and after they are
/// done. In the end every device has what the server has. Every entry is there once; twice only when two devices gave
/// it a name each. No line and no name anybody gave is lost, but for entries somebody deleted.
pub(crate) fn play(seed: u64, ways: &str, server: &dyn Bed, count: usize) {
    let mut dice = Dice(seed * 7919 + 13);
    let book = server.book().clone();
    let words = Words::of(server.kind());
    let devices: Vec<Device> = (0..count).map(|_| server.device()).collect();
    let (mut born, mut serial) = (0, 0);
    let mut lines: Vec<(usize, String)> = Vec::new(); // (entry, what was added)
    let mut names: BTreeMap<String, usize> = BTreeMap::new(); // names that nobody has replaced
    let mut named_by: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new(); // who renamed an entry
    let mut renames: BTreeMap<usize, usize> = BTreeMap::new();
    let mut deleted: BTreeSet<usize> = BTreeSet::new();
    let mut log: Vec<String> = Vec::new();
    for _ in 0..70 {
        let which = dice.roll(count);
        let d = &devices[which];
        serial += 1;
        let texts: Vec<(String, String)> = d.texts().into_iter().collect();
        match dice.roll(10) {
            0 | 1 if born < 12 => {
                born += 1;
                let name = format!("N{serial}");
                let url = book.entry(&format!("s{seed}n{born}{}", words.kind.suffix()));
                let new = Item::made_here(&url, &words.text(born, &name));
                d.shelf.update(&id_of(&url), |_| Ok(Some(new))).unwrap();
                names.insert(name, born);
            }
            2 | 3 if !texts.is_empty() => {
                let (id, text) = &texts[dice.roll(texts.len())];
                let line = format!("{}+{serial}", words.many);
                d.shelf.change(id, |t| Ok(t.replace(words.end, &format!("{line}\r\n{}", words.end)))).unwrap();
                lines.push((words.born(text), line));
            }
            4 | 5 if !texts.is_empty() => {
                let (id, text) = &texts[dice.roll(texts.len())];
                let (n, old, new) = (words.born(text), words.name(text), format!("N{serial}"));
                d.shelf.change(id, |t| Ok(t.replace(&format!("{}{old}", words.name), &format!("{}{new}", words.name)))).unwrap();
                log.push(format!("device {which}: {n} is {new}, was {old}"));
                names.remove(&old);
                names.insert(new, n);
                named_by.entry(n).or_default().insert(which);
                *renames.entry(n).or_default() += 1;
            }
            6 if !texts.is_empty() && dice.roll(3) == 0 => {
                let (id, text) = &texts[dice.roll(texts.len())];
                d.shelf.delete(id).unwrap();
                // now and then the person takes it back; an entry that was never sent is gone at once
                if dice.roll(3) == 0 && d.shelf.undelete(id).unwrap() {
                    log.push(format!("device {which}: takes the deletion of {} back", words.born(text)));
                } else {
                    log.push(format!("device {which}: deletes {}", words.born(text)));
                    deleted.insert(words.born(text));
                }
            }
            _ => {
                let faults: Vec<Fault> = (0..dice.roll(8))
                    .map(|_| [Fault::None, Fault::None, Fault::None, Fault::Before, Fault::After, Fault::Status(503)][dice.roll(6)])
                    .collect();
                server.fail(&faults);
                let left = std::sync::Mutex::new(dice.roll(40));
                let stop = || {
                    let mut left = left.lock().unwrap();
                    *left = left.saturating_sub(1);
                    *left == 0
                };
                let _ = server.requests();
                let (report, result) = sync(&d.client, &d.shelf, &book, &Options { retry_refused: false, copy_title: &title, stop: &stop });
                server.heal();
                log.push(format!("device {which}: {faults:?} {:?} -> {result:?}\n    {report:?}", server.requests()));
                assert!(report.refused.is_empty(), "seed {seed} {ways}: {:?}", report.refused);
            }
        }
    }
    let log = log.join("\n");
    let mut quiet = 0;
    for _ in 0..12 {
        for d in &devices {
            let (report, result) = d.sync();
            result.unwrap_or_else(|e| panic!("seed {seed} {ways}: {e}"));
            assert!(report.refused.is_empty(), "seed {seed} {ways}: refused {:?}\n{log}", report.refused);
            quiet = if report.received + report.sent + report.removed + report.waiting == 0 { quiet + 1 } else { 0 };
        }
    }
    assert!(quiet >= 6, "seed {seed} {ways}: the devices never come to rest");
    let by_id: BTreeMap<String, String> = server.entries().iter().map(|(name, text)| (id_of(&book.entry(name)), text.clone())).collect();
    for d in &devices {
        let here = d.texts();
        let odd: Vec<_> = d.shelf.load().unwrap().items.into_iter().filter(|(id, _)| here.contains_key(id) != by_id.contains_key(id)).collect();
        let missing: Vec<_> = by_id.iter().filter(|(id, _)| !here.contains_key(*id)).collect();
        assert!(odd.is_empty() && missing.is_empty(), "seed {seed} {ways}: {odd:#?} missing {missing:#?}\n{log}");
        for (id, text) in &here {
            assert!(same(text, &by_id[id]), "seed {seed} {ways}: {text} and {}", by_id[id]);
        }
    }
    for n in 1..=born {
        let there = by_id.values().filter(|t| words.born(t) == n).count();
        let namers = named_by.get(&n).map_or(0, BTreeSet::len);
        let most = if namers < 2 { 1 } else { 1 + renames[&n] };
        assert!(there <= most, "seed {seed} {ways}: entry {n} is there {there} times, {namers} devices renamed it\n{log}");
        assert!(there >= 1 || deleted.contains(&n), "seed {seed} {ways}: entry {n} is lost\n{log}");
    }
    for (n, line) in &lines {
        let found = by_id.values().any(|t| words.born(t) == *n && t.contains(&format!("{line}\r\n")));
        assert!(found || deleted.contains(n), "seed {seed} {ways}: {line} of entry {n} is lost\n{log}");
    }
    for (name, n) in &names {
        let found = by_id.values().any(|t| words.name(t) == *name);
        assert!(found || deleted.contains(n), "seed {seed} {ways}: the name {name} of entry {n} is lost\n{log}");
    }
}

#[test]
fn devices_with_faults_lose_nothing_and_double_nothing() {
    std::thread::scope(|s| {
        for ways in all_ways() {
            s.spawn(move || {
                for seed in 1..=SEEDS {
                    for (kind, count) in [(Kind::Contacts, 3), (Kind::Contacts, 1), (Kind::Events, 3), (Kind::Events, 1)] {
                        play(seed, &format!("{count} devices, {kind:?}, {ways:?}"), &Memory::new(ways.clone(), kind), count);
                    }
                }
            });
        }
    });
}

/// A program that is ended between the two files of a conflict: the version beside the entry is written, the entry
/// is not. The next sync makes no second copy, and what the person wrote into the copy meanwhile stays.
#[test]
fn a_stop_between_the_two_files_of_a_conflict_makes_no_second_copy() {
    let (server, book, a) = setup(Ways::default());
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Ann")));
    a.synced();
    let id = a.only().0;
    a.set(&id, "FN:Ann", "FN:Mine");
    server.write(&book, "1.vcf", Some(&card("u1", "FN:Theirs")));
    let file = a.shelf.dir().join("items").join(format!("{id}.json"));
    let (before, state) = (std::fs::read(&file).unwrap(), std::fs::read(a.shelf.dir().join("state.json")).unwrap());
    server.fail(&[Fault::None, Fault::None, Fault::None, Fault::Before]);
    let (report, _) = a.sync();
    assert_eq!(report.kept_both.len(), 1);
    let copy = report.kept_both[0].1.clone();
    server.heal();
    std::fs::write(&file, before).unwrap();
    std::fs::write(a.shelf.dir().join("state.json"), state).unwrap();
    a.set(&copy, "END:VCARD", "NOTE:written into the copy\r\nEND:VCARD");
    a.synced();
    a.synced();
    assert_eq!((a.texts().len(), server.entries(&book).len()), (2, 2));
    assert!(server.entries(&book).values().any(|t| t.contains("FN:Mine") && t.contains("NOTE:written into the copy")));
}
