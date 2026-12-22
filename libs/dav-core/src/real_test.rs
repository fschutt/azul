//! The tests against real servers (feature `real-server`): Radicale and Stalwart on this computer, started by
//! `scripts/ci/dav_server_setup.py`, which names them in `AZDAV_SERVERS`. No provider's account is ever used.
//!
//! What the server in memory plays, real ones do: they rewrite texts, order lines anew, answer without entity
//! tags, refuse a UID twice in ways of their own.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use azul_storage::testing::TempDir;
use chrono::NaiveDate;
use chrono_tz::Tz;

use super::sync_test::{play, Bed, Device};
use crate::{
    account::Accounts,
    account::account_test::MemoryRing,
    client::{Client, DavError, Fetched, Kind, Login},
    discover::{discover, DiscoverError, Names, Question},
    event::{edit, leave_out, view, Editor, Left, Which},
    fake::{Fault, Flaky},
    http::{Http, NetError, Request, Response},
    merge::same,
    net::{Net, Trust},
    round::round,
    sync::Options,
    url::Url,
    xml::{multistatus, request},
};

struct NoNames;

impl Names for NoNames {
    fn srv(&self, _: &str) -> Vec<(String, u16)> {
        Vec::new()
    }

    fn txt(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}

/// A server of the list.
#[derive(Clone, Debug)]
struct Server {
    name: String,
    url: String,
    user: String,
    password: String,
}

/// The servers over HTTP, for the test user `t<user>`.
fn servers(user: u32, tls: bool) -> Vec<Server> {
    let list = std::env::var("AZDAV_SERVERS").expect("AZDAV_SERVERS: run scripts/ci/dav_server_setup.py and read its dav-env.sh");
    let all: Vec<Server> = list
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some(Server {
                name: parts.next()?.to_string(),
                url: parts.next()?.to_string(),
                user: parts.next()?.replace("%s", &format!("t{user:02}")),
                password: parts.next()?.to_string(),
            })
        })
        .filter(|s| s.url.starts_with("https") == tls)
        .collect();
    assert!(!all.is_empty());
    if !tls {
        all.iter().for_each(Server::clear);
    }
    all
}

fn net(older: &[&str]) -> Arc<dyn Http> {
    let ca = std::env::var("AZDAV_CA").ok().filter(|p| !p.is_empty()).map(|p| vec![std::fs::read_to_string(p).unwrap()]);
    Arc::new(Net::new(&Trust { roots: ca, older_encryption: older.iter().map(|h| h.to_string()).collect() }).unwrap())
}

impl Server {
    fn question(&self) -> Question {
        Question { address: self.user.clone(), password: self.password.clone(), server: Some(self.url.clone()), ..Question::default() }
    }

    fn login(&self) -> Login {
        Login { user: self.user.clone(), password: self.password.clone() }
    }

    /// Where the collections of `kind` are.
    fn home(&self, kind: Kind) -> Url {
        let http = net(&[]);
        // a server that makes no collection by itself has none yet: the home is the user's folder
        let at = Url::parse(&self.url).unwrap();
        let client = Client::new(http, Some(self.login()), vec![at.host().to_string()]);
        let place = match (self.name.as_str(), kind) {
            ("stalwart", Kind::Contacts) => format!("/dav/card/{}/", self.user.replace('@', "%40")),
            ("stalwart", Kind::Events) => format!("/dav/cal/{}/", self.user.replace('@', "%40")),
            _ => format!("/{}/", self.user),
        };
        let home = at.join(&place).unwrap();
        // the first request of a user makes the folder at Radicale
        let _ = client.listing(&home);
        home
    }

    fn send(&self, method: &'static str, url: &Url, headers: &[(&'static str, &str)], body: Vec<u8>) -> Response {
        let login = [("Authorization", Client::login_header(&self.user, &self.password))];
        let request = Request {
            method,
            url: url.clone(),
            headers: login.into_iter().chain(headers.iter().map(|(name, value)| (*name, value.to_string()))).collect(),
            body,
            content_type: "application/xml; charset=utf-8",
            max_answer: 1 << 24,
        };
        net(&[]).send(&request).unwrap()
    }

    /// Takes the collections of earlier runs away: a server has a limit of them for one user (Stalwart: 507).
    fn clear(&self) {
        for kind in [Kind::Contacts, Kind::Events] {
            let home = self.home(kind);
            let all = self.send("PROPFIND", &home, &[("Depth", "1")], request("d:propfind", "<d:prop><d:resourcetype/></d:prop>"));
            for said in multistatus(&all.body).unwrap().said {
                let url = home.join(&said.href).unwrap();
                let name = url.path().trim_end_matches('/').rsplit('/').next().unwrap_or_default();
                if name.strip_prefix('c').and_then(|n| n.split_once('-')).is_some_and(|(run, n)| run.parse::<u32>().is_ok() && n.parse::<u64>().is_ok()) {
                    let gone = self.send("DELETE", &url, &[], Vec::new());
                    assert!(gone.status < 300 || gone.status == 404, "{}: {}", self.name, gone.status);
                }
            }
        }
    }

    /// A new collection.
    fn collection(&self, kind: Kind) -> Url {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let url = self.home(kind).entry(&format!("c{}-{n}", std::process::id())).as_folder();
        let kinds = match kind {
            Kind::Contacts => "<d:collection/><b:addressbook/>",
            Kind::Events => "<d:collection/><c:calendar/>",
        };
        let body = request("d:mkcol", &format!("<d:set><d:prop><d:resourcetype>{kinds}</d:resourcetype><d:displayname>Test {n}</d:displayname></d:prop></d:set>"));
        let mut answer = self.send("MKCOL", &url, &[], body);
        if answer.status >= 300 && kind == Kind::Events {
            let body = request("c:mkcalendar", &format!("<d:set><d:prop><d:displayname>Test {n}</d:displayname></d:prop></d:set>"));
            answer = self.send("MKCALENDAR", &url, &[], body);
        }
        assert!(answer.status < 300, "{}: {} {}", self.name, answer.status, String::from_utf8_lossy(&answer.body));
        url
    }
}

/// A real server as the games play it.
struct RealBed {
    kind: Kind,
    flaky: Arc<Flaky>,
    book: Url,
    login: Login,
}

impl RealBed {
    fn new(server: &Server, kind: Kind) -> RealBed {
        RealBed { kind, flaky: Arc::new(Flaky::new(net(&[]))), book: server.collection(kind), login: server.login() }
    }

    fn device(&self, kind: Kind) -> Device {
        Device::over(self.flaky.clone(), self.login.clone(), &self.book, kind)
    }
}

impl Bed for RealBed {
    fn book(&self) -> &Url {
        &self.book
    }

    fn kind(&self) -> Kind {
        self.kind
    }

    fn device(&self) -> Device {
        RealBed::device(self, self.kind)
    }

    fn fail(&self, faults: &[Fault]) {
        self.flaky.fail(faults);
    }

    fn heal(&self) {
        self.flaky.heal();
    }

    fn entries(&self) -> BTreeMap<String, String> {
        entries(&self.login, &self.book, self.kind)
    }

    fn requests(&self) -> Vec<String> {
        self.flaky.requests()
    }
}

/// What the server has, read by a client of its own.
fn entries(login: &Login, at: &Url, kind: Kind) -> BTreeMap<String, String> {
    let client = Client::new(net(&[]), Some(login.clone()), vec![at.host().to_string()]);
    let urls: Vec<Url> = client.listing(at).unwrap().changed.into_iter().map(|(u, _)| u).collect();
    let mut out = BTreeMap::new();
    for batch in urls.chunks(20) {
        for got in client.fetch(at, kind, batch).unwrap() {
            let Fetched::Entry { url, text, .. } = got else { panic!("{got:?}") };
            out.insert(url.path().rsplit('/').next().unwrap().to_string(), text);
        }
    }
    out
}

fn no(_: &str) -> String {
    String::from("Tea (mine)")
}

fn go() -> bool {
    false
}

#[test]
#[cfg_attr(not(feature = "real-server"), ignore = "needs the servers of scripts/ci/dav_server_setup.py")]
fn real_an_account_is_found_kept_and_synced() {
    for server in servers(1, false) {
        for kind in [Kind::Contacts, Kind::Events] {
            let _ = server.collection(kind);
        }
        let http = net(&[]);
        let found = discover(&server.question(), &http, &NoNames).unwrap_or_else(|e| panic!("{}: {e}", server.name));
        println!("{}: {:#?}", server.name, found);
        for kind in [Kind::Contacts, Kind::Events] {
            assert!(found.collections.iter().any(|(k, a)| *k == kind && a.writable && a.name.starts_with("Test")), "{}: {kind:?}", server.name);
        }
        let wrong = Question { password: "wrong".into(), ..server.question() };
        assert_eq!(discover(&wrong, &http, &NoNames).unwrap_err(), DiscoverError::Dav(DavError::Login), "{}", server.name);
        let dir = TempDir::new("dav-real");
        let accounts = Accounts::new(dir.path());
        let account = accounts.add("t", &found, &[], &server.password, &MemoryRing::default(), |_, _| true).unwrap();
        for kind in [Kind::Contacts, Kind::Events] {
            let done = round(&accounts, &account.id, kind, &http, &server.password, true, &Options { retry_refused: false, copy_title: &no, stop: &go });
            assert_eq!(done.first_problem(), None, "{}: {done:?}", server.name);
        }
    }
}

const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:real-1\r\nN:Weber;Robin;A.;Dr.;\r\nFN:Dr. Robin A. Weber\r\nORG:Werft\\, Nord;Bau\r\n\
    item1.TEL;TYPE=pref:+49 1\r\nitem1.X-ABLabel:Boot\r\nTEL;TYPE=CELL,VOICE:+49 2\r\nEMAIL;TYPE=INTERNET,WORK:robin@example.org\r\n\
    ADR;TYPE=HOME:;;Weg 1\\, Hof;Köln;;50667;Deutschland\r\nBDAY:1987-03-14\r\nNOTE:eins\\nzwei; drei\\, vier\r\nCATEGORIES:Boot,Freunde\r\n\
    PHOTO;ENCODING=b;TYPE=PNG:iVBORw0KGgo=\r\nX-SOCIALPROFILE;TYPE=mastodon:https://example.social/@robin\r\nX-AZLIN-TEST;X-PARAM=\"a;b\":kept\r\nEND:VCARD\r\n";

#[test]
#[cfg_attr(not(feature = "real-server"), ignore = "needs the servers of scripts/ci/dav_server_setup.py")]
fn real_a_contact_loses_nothing_on_the_way() {
    for server in servers(2, false) {
        let bed = RealBed::new(&server, Kind::Contacts);
        let (a, b) = (bed.device(Kind::Contacts), bed.device(Kind::Contacts));
        let id = a.shelf.add(&bed.book, CARD).unwrap();
        a.synced();
        b.synced();
        let there = b.only().1;
        println!("{} keeps the card as:\n{there}", server.name);
        assert!(same(&there, CARD), "{}: {there}", server.name);
        b.set(&id, "+49 2", "+49 3");
        b.synced();
        a.synced();
        let back = a.only().1;
        assert!(same(&back, &CARD.replace("+49 2", "+49 3")), "{}: {back}", server.name);
        a.shelf.delete(&id).unwrap();
        a.synced();
        assert!(bed.entries().is_empty());
        assert_eq!(b.synced().removed, 1);
    }
}

const SERIES: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nBEGIN:DAYLIGHT\r\n\
    TZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nTZNAME:CEST\r\nDTSTART:19700329T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nEND:DAYLIGHT\r\n\
    BEGIN:STANDARD\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nTZNAME:CET\r\nDTSTART:19701025T030000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\n\
    END:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:series-1\r\nDTSTAMP:20260101T000000Z\r\nDTSTART;TZID=Europe/Berlin:20260601T090000\r\n\
    DTEND;TZID=Europe/Berlin:20260601T100000\r\nRRULE:FREQ=WEEKLY;COUNT=6\r\nSUMMARY:Tea\\, green\r\nLOCATION:Hall\r\nX-AZLIN-TEST;X-PARAM=1:kept\r\n\
    BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Tea\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

#[test]
#[cfg_attr(not(feature = "real-server"), ignore = "needs the servers of scripts/ci/dav_server_setup.py")]
fn real_a_series_with_changed_and_left_out_dates() {
    let day = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
    let to = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    let now = day(1).and_hms_opt(8, 0, 0).unwrap();
    let editor = Editor { zone: Tz::Europe__Berlin, now, me: &[] };
    for server in servers(3, false) {
        let bed = RealBed::new(&server, Kind::Events);
        let (a, b) = (bed.device(Kind::Events), bed.device(Kind::Events));
        let id = a.shelf.add(&bed.book, SERIES).unwrap();
        a.synced();
        b.synced();
        assert!(same(&b.only().1, SERIES), "{}: {}", server.name, b.only().1);
        // one device leaves a date out, the other one moves another date
        a.shelf.change(&id, |t| match leave_out(t, &Which::Date("20260608T090000".into()), &editor).unwrap() {
            Left::Text(t) => Ok(t),
            Left::Nothing => Err("nothing left".into()),
        }).unwrap();
        b.shelf.change(&id, |t| {
            let which = Which::Date("20260615T090000".into());
            let before = crate::event::date_shown(t, &which, Tz::Europe__Berlin).unwrap();
            let mut after = before.clone();
            after.start = chrono::NaiveTime::from_hms_opt(11, 0, 0).unwrap();
            after.end = chrono::NaiveTime::from_hms_opt(12, 0, 0).unwrap();
            Ok(edit(t, &before, &after, &editor).unwrap())
        }).unwrap();
        a.synced();
        let report = b.synced();
        assert!(report.kept_both.is_empty(), "{}: {report:?}", server.name);
        a.synced();
        for d in [&a, &b] {
            let text = d.only().1;
            let shown = view(&text, Tz::Europe__Berlin, to).unwrap();
            assert_eq!(shown.len(), 2, "{}: {shown:?}", server.name);
            let whole = shown.iter().find(|s| s.which == Which::Whole).unwrap();
            assert_eq!(whole.except, vec![day(8), day(15)], "{}: {text}", server.name);
            assert_eq!(whole.reminder, Some(15));
            assert!(text.contains("X-AZLIN-TEST"), "{}: {text}", server.name);
        }
        // both move the series: both are kept
        a.shelf.change(&id, |t| Ok(t.replace("SUMMARY:Tea\\, green", "SUMMARY:A"))).unwrap();
        b.shelf.change(&id, |t| Ok(t.replace("SUMMARY:Tea\\, green", "SUMMARY:B"))).unwrap();
        a.synced();
        assert_eq!(b.synced().kept_both.len(), 1, "{}", server.name);
        a.synced();
        assert_eq!((a.texts().len(), entries(&bed.login, &bed.book, Kind::Events).len()), (2, 2), "{}", server.name);
    }
}

#[test]
#[cfg_attr(not(feature = "real-server"), ignore = "needs the servers of scripts/ci/dav_server_setup.py")]
fn real_devices_with_faults_lose_nothing_and_double_nothing() {
    std::thread::scope(|s| {
        for server in servers(4, false) {
            s.spawn(move || {
                for seed in 1..=12 {
                    for (kind, count) in [(Kind::Contacts, 3), (Kind::Contacts, 1), (Kind::Events, 3), (Kind::Events, 1)] {
                        play(seed, &format!("{count} devices, {kind:?}, {}", server.name), &RealBed::new(&server, kind), count);
                    }
                }
            });
        }
    });
}

#[test]
#[cfg_attr(not(feature = "real-server"), ignore = "needs the servers of scripts/ci/dav_server_setup.py")]
fn real_a_server_with_an_older_encryption_is_refused_until_it_is_allowed() {
    for server in servers(5, true) {
        let ask = |older: &[&str]| discover(&server.question(), &net(older), &NoNames);
        // The OpenSSL of the test host decides which key exchanges the server has; the set-up script says which.
        let first = ask(&[]);
        if std::env::var("AZDAV_TLS").as_deref() == Ok("classical") {
            assert!(matches!(&first, Err(DiscoverError::Dav(DavError::Net(NetError::OldEncryption(host)))) if host == "127.0.0.1"), "{first:?}");
            let after = ask(&["127.0.0.1"]);
            assert!(!matches!(after, Err(DiscoverError::Dav(DavError::Net(_)))), "{after:?}");
        } else {
            assert!(!matches!(first, Err(DiscoverError::Dav(DavError::Net(_)))), "{first:?}");
        }
        // a certificate nobody trusted signed is never taken
        let http: Arc<dyn Http> = Arc::new(Net::new(&Trust { roots: None, older_encryption: vec!["127.0.0.1".into()] }).unwrap());
        let strange = discover(&server.question(), &http, &NoNames);
        assert!(matches!(strange, Err(DiscoverError::Dav(DavError::Net(NetError::Certificate(_))))), "{strange:?}");
    }
}
