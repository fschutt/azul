use azlin_keys::SeededEntropy;
use azlin_linkkit::testing::{elsewhere, manifest, refused, send_to, Connection, Storage, DEVICE, NOON, PIECE};
use azlin_wire::{
    refuse::{Missing, NotFound, Refusal},
    values::{Seconds, Setting},
    verbs::{Guesses, LinkExpiry, LinkOpened, LoginOutcome},
};

use super::*;

const FILES: [(&str, &[u8]); 2] = [("Offer/plan.txt", b"the plan"), ("Offer/price.txt", b"12 EUR")];

fn storage(password: Option<&str>) -> Storage {
    Storage::new(&FILES, password, None, PIECE, &mut SeededEntropy::from_u64(1))
}

/// A visitor, his connections, and all that the page got to see.
struct Page {
    visitor: Visitor,
    connections: Vec<(u32, Connection)>,
    seen: Vec<String>,
}

impl Page {
    fn new() -> Page {
        Page::of(Storage::link("https://open.example.org"))
    }

    fn of(link: LinkUrl) -> Page {
        Page { visitor: Visitor::new(link), connections: Vec::new(), seen: Vec::new() }
    }

    fn talk(&mut self, storage: &mut Storage, number: u32, frame: &[u8]) -> Vec<u8> {
        if !self.connections.iter().any(|(known, _)| *known == number) {
            let mut connection = Connection::default();
            let answer = storage.answer_on(&mut connection, &self.visitor.hello(number).unwrap());
            if !is_welcome(&answer) {
                return answer;
            }
            self.connections.push((number, connection));
        }
        let (_, connection) = self.connections.iter_mut().find(|(known, _)| *known == number).unwrap();
        storage.answer_on(connection, frame)
    }

    /// Goes on until there is something to show.
    fn forward(&mut self, storage: &mut Storage) -> Value {
        for _ in 0..50 {
            match self.visitor.next() {
                Turn::Ask { connection, frame } => {
                    let answer = self.talk(storage, connection, &frame);
                    self.visitor.heard(Some(&answer));
                }
                Turn::Work => self.visitor.act(Act::Work),
                Turn::Device => self.visitor.act(Act::Device(DEVICE)),
                Turn::Show(json) => {
                    self.seen.push(json.clone());
                    return serde_json::from_str(&json).unwrap();
                }
            }
        }
        panic!("it never shows anything")
    }

    fn does(&mut self, act: Act<'_>, storage: &mut Storage) -> Value {
        self.visitor.act(act);
        let shown = self.forward(storage);
        self.visitor.act(Act::Take);
        shown
    }

    fn read(&mut self, storage: &mut Storage, index: usize) -> Vec<u8> {
        let mut file = self.visitor.read(index).unwrap();
        let mut out = Vec::new();
        loop {
            match file.step().unwrap() {
                crate::files::Step::Ask(need) => {
                    let (question, connection, frame) = self.visitor.part(&need).unwrap();
                    let answer = self.talk(storage, connection, &frame);
                    match self.visitor.part_came(&mut file, &need, &question, Some(&answer)) {
                        Came::Fed => {}
                        Came::OldCredential => assert_eq!(self.forward(storage)["show"], "files"),
                        Came::Stopped(json) => panic!("{json}"),
                    }
                }
                crate::files::Step::Fetch { address, .. } => panic!("no address is known here: {address}"),
                crate::files::Step::Bytes(bytes) => out.extend(bytes),
                crate::files::Step::Whole => return out,
            }
        }
    }
}

/// The page shows the files and what the person can do. Whoever reads along in the page learns no server of the storage, no
/// credential, and no key.
#[test]
fn what_the_page_sees_has_no_server_and_no_secret() {
    let mut storage = storage(Some("apple tree"));
    storage.takes_files(&send_to(0xab), &mut SeededEntropy::from_u64(2));
    let mut page = Page::new();
    let front = page.forward(&mut storage);
    assert_eq!(
        front,
        json!({ "show": "front", "file": false, "title": null, "message": null, "password": true, "named": false, "app": false })
    );
    assert_eq!(page.does(Act::Open, &mut storage), json!({ "show": "password", "left": null }));
    assert_eq!(page.does(Act::Password("apple trea"), &mut storage), json!({ "show": "password", "left": 4 }));
    let files = page.does(Act::Password("apple tree"), &mut storage);
    assert_eq!(
        files,
        json!({
            "show": "files", "id": "abcdefghijkl", "title": "Offer", "message": "Hello Ben",
            "download": true, "watermark": false, "app": true, "takes": true, "broken": false,
            "files": [{ "name": "Offer/plan.txt", "size": 8 }, { "name": "Offer/price.txt", "size": 6 }],
        })
    );
    assert_eq!(page.read(&mut storage, 1), b"12 EUR");
    assert_eq!(page.does(Act::GoOn, &mut storage), files);

    let secret = Storage::link("x:").to_text().split_once('#').unwrap().1.to_string();
    let request = "abab";
    for json in &page.seen {
        for word in ["://", "seed", "node", "server", "address", "credential", request, secret.as_str(), "apple"] {
            assert!(!json.contains(word), "{word} in {json}");
        }
    }
}

/// The storage names a key of its own for the files that somebody sends back. The files of the link are still good.
#[test]
fn the_page_says_when_a_link_takes_files_with_a_wrong_key() {
    let mut storage = storage(None);
    storage.takes_files(&send_to(1), &mut SeededEntropy::from_u64(2));
    let Setting::Is(request) = &mut storage.open.request else { panic!() };
    request.id = send_to(2).request;
    let mut page = Page::new();
    page.forward(&mut storage);
    let files = page.does(Act::Open, &mut storage);
    assert_eq!((&files["app"], &files["broken"]), (&json!(false), &json!(true)));
    assert_eq!(page.read(&mut storage, 0), b"the plan");
}

#[test]
fn a_file_is_read_on_after_the_computer_slept() {
    let mut storage = storage(None);
    let mut page = Page::new();
    page.forward(&mut storage);
    page.does(Act::Open, &mut storage);
    assert_eq!(page.read(&mut storage, 0), b"the plan");
    // The credential is over, and the storage has closed the connections.
    storage.credentials += 1;
    page.connections.clear();
    assert_eq!(page.read(&mut storage, 1), b"12 EUR");
    assert!(page.visitor.hello(1).is_none(), "nobody begins with the first credential again");
    assert!(page.visitor.hello(2).is_some() && page.visitor.hello(NOBODY).is_some());
}

/// Somebody puts a file into a live folder while the visitor saves the ones he sees. The numbers of the page belong to the list that it
/// shows.
#[test]
fn a_newer_list_counts_when_the_page_shows_it() {
    let mut storage = storage(None);
    let mut page = Page::new();
    page.forward(&mut storage);
    page.does(Act::Open, &mut storage);
    let old = page.read(&mut storage, 0);

    let mut entropy = SeededEntropy::from_u64(9);
    let newer = Storage::new(&[("A new file.txt", b"new")], None, None, PIECE, &mut entropy);
    storage.packs.extend(newer.packs);
    storage.list = newer.list;
    storage.open.manifest = manifest(2);
    page.visitor.act(Act::GoOn);
    let files = page.forward(&mut storage);
    assert_eq!(files["files"][0]["name"], "A new file.txt");
    assert_eq!(page.read(&mut storage, 0), old);
    page.visitor.act(Act::Take);
    assert_eq!(page.read(&mut storage, 0), b"new");
}

#[test]
fn every_reason_to_stop_has_a_word_for_the_page() {
    let day = Seconds::new(86_400).unwrap();
    let noon = NOON.as_secs();
    for (says, why, again, time, wait) in [
        (LinkOpened::SignIn, "app", false, None, None),
        (LinkOpened::NotForYou, "others", false, None, None),
        (LinkOpened::AskFirst { request: Setting::Unset }, "app", false, None, None),
        (LinkOpened::Ended, "ended", false, None, None),
        (LinkOpened::Used, "used", false, None, None),
        (LinkOpened::Blocked, "blocked", false, None, None),
        (LinkOpened::Paused, "paused", true, None, None),
        (LinkOpened::NotYet { opens: NOON }, "early", true, Some(noon), None),
        (LinkOpened::Expired { by: LinkExpiry::Date }, "expired", false, None, None),
        (LinkOpened::NoBytesLeft, "used_up", false, None, None),
        (LinkOpened::TooManyDevices, "devices", false, None, None),
        (LinkOpened::EnoughForToday { wait: day }, "today", true, None, Some(86_400u64)),
    ] {
        let mut storage = storage(None);
        let mut page = Page::new();
        page.forward(&mut storage);
        storage.says.push_back(says);
        let shown = page.does(Act::Open, &mut storage);
        assert_eq!(shown, json!({ "show": "stopped", "why": why, "again": again, "time": time, "wait": wait }));
    }
    for (whose, why) in [(Guesses::Yours, "tries"), (Guesses::Everybodys, "tries_of_all")] {
        let mut storage = storage(Some("apple tree"));
        let mut page = Page::new();
        page.forward(&mut storage);
        page.does(Act::Open, &mut storage);
        storage.login_says.push_back(LoginOutcome::TooMany { whose, until: NOON });
        let shown = page.does(Act::Password("apple tree"), &mut storage);
        assert_eq!((&shown["why"], &shown["time"]), (&json!(why), &json!(noon)));
    }
}

#[test]
fn a_link_for_the_apps_is_not_opened_here() {
    let mut storage = storage(None);
    storage.face.app_only = Switch::On;
    let mut page = Page::new();
    assert_eq!(page.forward(&mut storage)["app"], true);
    assert_eq!(page.does(Act::Open, &mut storage)["why"], "app");
}

/// Example: the company has servers of its own, and a page of its own that asks them. Its links name these servers, because AzDrive does not know them. The
/// page of the company opens such a link, and the page of Azlin, which asks other servers, leads to AzDrive.
#[test]
fn a_link_that_names_its_storage_opens_where_the_host_asks_that_storage() {
    let link = || Storage::link("https://open.example.org").at_storage(elsewhere());
    let mut storage = storage(None);
    let mut page = Page::of(link());
    page.forward(&mut storage);
    assert_eq!(page.does(Act::Open, &mut storage)["show"], "files");

    for (link, why) in [(link(), "app"), (Storage::link("https://open.example.org"), "gone")] {
        let mut page = Page::of(link);
        assert!(matches!(page.visitor.next(), Turn::Ask { .. }));
        page.visitor.heard(Some(&refused(Refusal::NotFound(NotFound { what: Missing::Link }))));
        let Turn::Show(json) = page.visitor.next() else { panic!("there is an answer") };
        assert_eq!(serde_json::from_str::<Value>(&json).unwrap()["why"], why);
    }
}

/// The key is sealed to devices of a person, and a page has no key of a person.
#[test]
fn a_link_for_named_people_is_for_others_here() {
    let mut storage = Storage::new(&FILES, None, Some(&[8; 32]), PIECE, &mut SeededEntropy::from_u64(1));
    let mut page = Page::new();
    assert_eq!(page.forward(&mut storage)["title"], Value::Null);
    assert_eq!(page.does(Act::Open, &mut storage)["why"], "others");
}

#[test]
fn a_lost_connection_can_be_tried_again() {
    let mut storage = storage(None);
    let mut page = Page::new();
    page.visitor.heard(None);
    let shown = page.forward(&mut storage);
    assert_eq!((&shown["why"], &shown["again"]), (&json!("offline"), &json!(true)));
    assert_eq!(page.does(Act::Again, &mut storage)["show"], "front");
    page.does(Act::Open, &mut storage);
    let mut file = page.visitor.read(0).unwrap();
    let Ok(crate::files::Step::Ask(need)) = file.step() else { panic!() };
    let (question, _, _) = page.visitor.part(&need).unwrap();
    let Came::Stopped(json) = page.visitor.part_came(&mut file, &need, &question, None) else { panic!() };
    assert!(json.contains("offline"), "{json}");
    assert_eq!(page.read(&mut storage, 0), b"the plan", "the visit is as it was");
}

#[test]
fn only_an_answer_to_the_hello_is_a_welcome() {
    let mut storage = storage(None);
    let visitor = Visitor::new(Storage::link("https://open.example.org"));
    let answer = storage.answer_on(&mut Connection::default(), &visitor.hello(NOBODY).unwrap());
    assert!(is_welcome(&answer));
    for bad in [&answer[..answer.len() - 1], b"<html>404</html>", b""] {
        assert!(!is_welcome(bad));
    }
}

/// The page has a sentence for each word in both of its languages, and its numbers are the ones of the C functions.
#[test]
fn the_page_knows_every_word_and_every_number() {
    let page = include_str!("../page/page.js");
    let wait = Seconds::new(1).unwrap();
    let every = [
        Stop::NotThere,
        Stop::Ended,
        Stop::Used,
        Stop::Blocked,
        Stop::Paused,
        Stop::NotYet { opens: NOON },
        Stop::Expired { by: LinkExpiry::Idle },
        Stop::UsedUp,
        Stop::TooManyDevices,
        Stop::EnoughForToday { wait },
        Stop::SignIn,
        Stop::NotForYou,
        Stop::AskFirst,
        Stop::AppOnly,
        Stop::TooManyTries { until: NOON },
        Stop::TooManyTriesOfAll { until: NOON },
        Stop::Closed,
        Stop::Newer,
        Stop::NoMemory,
        Stop::NoConnection,
        Stop::Busy { wait: std::time::Duration::ZERO },
        Stop::Odd,
    ];
    for stop in every {
        let shown = stopped(stop);
        let sentence = format!("\n    {}: \"", shown["why"].as_str().unwrap());
        assert_eq!(page.matches(&sentence).count(), 2, "{sentence}");
    }

    use crate::abi;
    let worker = include_str!("../page/worker.js");
    for (name, number) in [
        ("WHOLE", abi::WHOLE),
        ("FETCH", abi::FETCH),
        ("BYTES", abi::BYTES),
        ("ASK", abi::ASK),
        ("WORK", abi::WORK),
        ("DEVICE", abi::DEVICE),
        ("SHOW", abi::SHOW),
        ("OLD_CREDENTIAL", abi::OLD_CREDENTIAL),
        ("STOPPED", abi::STOPPED),
        ("NO_LINK", abi::NO_LINK),
        ("NO_KEY", abi::NO_KEY),
        ("NO_MEMORY", abi::NO_MEMORY),
        ("NEWER", abi::NEWER),
    ] {
        assert!(worker.contains(&format!("\nconst {name} = {number};\n")), "{name}");
    }
    let what = format!(
        "const DO = {{ open: {}, agree: {}, password: {}, again: {}, work: {}, device: {}, goOn: {}, take: {} }};",
        abi::DO_OPEN,
        abi::DO_AGREE,
        abi::DO_PASSWORD,
        abi::DO_AGAIN,
        abi::DO_WORK,
        abi::DO_DEVICE,
        abi::DO_GO_ON,
        abi::DO_TAKE
    );
    assert!(worker.contains(&what), "{what}");
}
