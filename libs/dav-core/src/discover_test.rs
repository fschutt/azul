use std::sync::{Arc, Mutex};

use super::{discover, DiscoverError, Names, Question};
use crate::{
    client::{DavError, Kind},
    fake::{Fake, Ways},
    http::{Http, NetError, Request, Response},
    url::UrlError,
};

/// Records of a test.
#[derive(Default)]
struct Records(Vec<(&'static str, &'static str, u16)>, Vec<(&'static str, &'static str)>);

impl Names for Records {
    fn srv(&self, name: &str) -> Vec<(String, u16)> {
        self.0.iter().filter(|r| r.0 == name).map(|r| (r.1.to_string(), r.2)).collect()
    }

    fn txt(&self, name: &str) -> Vec<String> {
        self.1.iter().filter(|r| r.0 == name).map(|r| r.1.to_string()).collect()
    }
}

/// Several hosts, and who was told a password.
struct Hosts {
    servers: Vec<Fake>,
    told: Mutex<Vec<String>>,
}

impl Http for Hosts {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        if request.headers.iter().any(|(n, _)| *n == "Authorization") {
            self.told.lock().unwrap().push(request.url.host().to_string());
        }
        match self.servers.iter().find(|s| s.host == request.url.host()) {
            Some(server) => server.send(request),
            None => Err(NetError::Offline("no such host".into())),
        }
    }
}

fn hosts(names: &[&str]) -> Arc<Hosts> {
    let servers = names
        .iter()
        .map(|host| {
            let server = Fake::new(host, "ann@example.org", "pw", Ways::default());
            let _ = server.collection(Kind::Contacts, "People & more");
            let _ = server.collection(Kind::Events, "home");
            server
        })
        .collect();
    Arc::new(Hosts { servers, told: Mutex::default() })
}

fn ask(hosts: &Arc<Hosts>, records: &Records, question: &Question) -> Result<super::Found, DiscoverError> {
    let http: Arc<dyn Http> = hosts.clone();
    discover(question, &http, records)
}

fn ann() -> Question {
    Question { address: "Ann <ann@example.org>".into(), password: "pw".into(), ..Question::default() }
}

#[test]
fn the_domains_well_known_address_leads_to_the_books_and_calendars() {
    let net = hosts(&["example.org"]);
    let found = ask(&net, &Records::default(), &ann()).unwrap();
    assert_eq!((found.user.as_str(), found.hosts.as_slice()), ("ann@example.org", &["example.org".to_string()][..]));
    let names: Vec<(Kind, &str)> = found.collections.iter().map(|(k, a)| (*k, a.name.as_str())).collect();
    assert_eq!(names, vec![(Kind::Contacts, "People & more"), (Kind::Events, "home")]);
    let calendar = &found.collections[1].1;
    assert_eq!((calendar.colour.as_deref(), calendar.writable, calendar.can_sync), (Some("#ff8800"), true, true));
    assert_eq!(found.emails, vec!["me@example.org", "ann@example.org"]);
    assert_eq!(found.homes.len(), 2);
}

/// The DNS is answered by whoever runs the network, and a mail provider may give names below its domain to its customers.
#[test]
fn a_host_only_the_dns_names_needs_a_word_also_below_the_domain() {
    let net = hosts(&["dav.example.org"]);
    let records = Records(vec![("_carddavs._tcp.example.org", "dav.example.org", 443), ("_caldavs._tcp.example.org", "dav.example.org", 443)], vec![("_caldavs._tcp.example.org", "path=/dav/")]);
    assert_eq!(ask(&net, &records, &ann()).unwrap_err(), DiscoverError::OtherHost("dav.example.org".into()));
    assert!(net.told.lock().unwrap().is_empty());
    let found = ask(&net, &records, &Question { approved: vec!["dav.example.org".into()], ..ann() }).unwrap();
    assert_eq!(found.hosts, vec!["dav.example.org"]);
    assert_eq!(found.collections.len(), 2);
}

#[test]
fn a_strange_host_gets_no_password_before_the_person_says_so() {
    let net = hosts(&["mail.hoster.example"]);
    let records = Records(vec![("_carddavs._tcp.example.org", "mail.hoster.example", 443), ("_caldavs._tcp.example.org", "mail.hoster.example", 443)], vec![]);
    assert_eq!(ask(&net, &records, &ann()).unwrap_err(), DiscoverError::OtherHost("mail.hoster.example".into()));
    assert!(net.told.lock().unwrap().is_empty(), "{:?}", net.told.lock().unwrap());
    let question = Question { approved: vec!["mail.hoster.example".into()], ..ann() };
    assert_eq!(ask(&net, &records, &question).unwrap().hosts, vec!["mail.hoster.example"]);
}

#[test]
fn a_wrong_password_is_tried_once() {
    let net = hosts(&["example.org"]);
    let question = Question { password: "no".into(), ..ann() };
    assert_eq!(ask(&net, &Records::default(), &question).unwrap_err(), DiscoverError::Dav(DavError::Login));
    assert_eq!(net.told.lock().unwrap().len(), 1);
}

#[test]
fn a_typed_server_is_the_only_one_asked() {
    let net = hosts(&["cloud.example.net", "example.org"]);
    for server in ["cloud.example.net", "https://cloud.example.net/dav/", "https://cloud.example.net"] {
        let question = Question { server: Some(server.into()), ..ann() };
        assert_eq!(ask(&net, &Records::default(), &question).unwrap().hosts, vec!["cloud.example.net"], "{server}");
    }
    // one calendar alone
    let question = Question { server: Some("https://cloud.example.net/dav/cal/me/home/".into()), ..ann() };
    let found = ask(&net, &Records::default(), &question).unwrap();
    assert!(found.collections.iter().any(|(k, a)| *k == Kind::Events && a.name == "home"));
    let open = Question { server: Some("http://cloud.example.net".into()), ..ann() };
    assert_eq!(ask(&net, &Records::default(), &open).unwrap_err(), DiscoverError::BadServer(UrlError::NotEncrypted));
}

#[test]
fn what_cannot_be_found_is_said() {
    let net = hosts(&[]);
    let asked = |address: &str| ask(&net, &Records::default(), &Question { address: address.into(), ..ann() }).unwrap_err();
    assert_eq!(asked("ann"), DiscoverError::NotAnAddress);
    assert_eq!(asked(""), DiscoverError::NotAnAddress);
    assert_eq!(asked("ann@gmail.com"), DiscoverError::NotOffered("Google"));
    assert_eq!(asked("ann@outlook.com"), DiscoverError::NotOffered("Microsoft"));
    assert!(matches!(asked("ann@example.org"), DiscoverError::Dav(DavError::Net(_))));
    assert_eq!(super::wants_app_password("ann@me.com"), Some("iCloud"));
    assert_eq!(super::wants_app_password("ann@example.org"), None);
}
