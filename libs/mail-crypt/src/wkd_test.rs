use std::collections::BTreeMap;

use super::*;
use crate::fake::FakeEngine;

/// A web of canned answers that writes down what it was asked.
#[derive(Default)]
struct Web {
    pages: BTreeMap<String, Answer>,
    asked: Vec<String>,
}

impl Fetch for Web {
    fn get(&mut self, url: &Url, _: usize) -> Answer {
        self.asked.push(url.text());
        self.pages.get(&url.text()).cloned().unwrap_or(Answer::Response { status: 404, location: None, body: Vec::new() })
    }
}

const ADVANCED: &str = "https://openpgpkey.example.org/.well-known/openpgpkey/example.org/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe";
const DIRECT: &str = "https://example.org/.well-known/openpgpkey/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe";

fn page(body: &[u8]) -> Answer {
    Answer::Response { status: 200, location: None, body: body.to_vec() }
}

fn moved(to: &str) -> Answer {
    Answer::Response { status: 302, location: Some(to.into()), body: Vec::new() }
}

fn web(pages: &[(&str, Answer)]) -> Web {
    Web { pages: pages.iter().map(|(u, a)| (u.to_string(), a.clone())).collect(), asked: Vec::new() }
}

fn ask_for(address: &str, web: &mut Web) -> Result<Option<Cert>, Error> {
    look_up(address, web, &FakeEngine, &Limits::default())
}

fn joe() -> Vec<u8> {
    FakeEngine::key(1, "Joe <joe.doe@example.org>").cert.data
}

#[test]
fn the_places_of_the_draft_example() {
    let places = places("Joe.Doe@Example.ORG").unwrap();
    assert_eq!(places.advanced.text(), ADVANCED);
    assert_eq!(places.direct.text(), DIRECT);
    assert_eq!(super::places("a+b/c@x.org").unwrap().direct.path.split_once("?l=").unwrap().1, "a%2Bb%2Fc");
}

#[test]
fn z_base_32_of_every_rest() {
    // Test vectors of the z-base-32 paper for whole bytes, and the lengths in between.
    assert_eq!(zbase32(&[0xf0, 0xbf, 0xc7]), "6n9hq");
    assert_eq!(zbase32(&[0xd4, 0x7a, 0x04]), "4t7ye");
    assert_eq!(zbase32(&[]), "");
    assert_eq!((1..=5).map(|n| zbase32(&vec![0u8; n]).len()).collect::<Vec<_>>(), [2, 4, 5, 7, 8]);
}

#[test]
fn an_address_without_a_public_domain_is_not_asked() {
    for bad in
        ["joe@localhost", "joe@127.0.0.1", "joe@10", "joe@example.org:8443", "joe@exa_mple.org", "joe@bücher.example", "joe", "joe@example.org/x"]
    {
        let mut web = Web::default();
        assert!(matches!(ask_for(bad, &mut web), Err(Error::Refused(_))), "{bad}");
        assert!(web.asked.is_empty(), "{bad}");
    }
}

#[test]
fn the_advanced_place_comes_first_and_the_direct_one_only_when_its_name_is_missing() {
    let mut there = web(&[(ADVANCED, page(&joe())), (DIRECT, page(b"never read"))]);
    assert!(ask_for("Joe.Doe@example.org", &mut there).unwrap().is_some());
    assert_eq!(there.asked, [ADVANCED]);
    let mut no_name = web(&[(ADVANCED, Answer::NoSuchName), (DIRECT, page(&joe()))]);
    assert!(ask_for("Joe.Doe@example.org", &mut no_name).unwrap().is_some());
    assert_eq!(no_name.asked, [ADVANCED, DIRECT]);
    // A place that is disturbed, or says that there is no key, ends the search.
    for first in [Answer::Failed, Answer::Response { status: 500, location: None, body: Vec::new() }] {
        let mut disturbed = web(&[(ADVANCED, first), (DIRECT, page(&joe()))]);
        assert!(ask_for("Joe.Doe@example.org", &mut disturbed).is_err());
        assert_eq!(disturbed.asked, [ADVANCED]);
    }
    let mut none = web(&[(DIRECT, page(&joe()))]);
    assert_eq!(ask_for("Joe.Doe@example.org", &mut none), Ok(None));
}

#[test]
fn a_redirect_stays_on_its_host() {
    let near = "https://openpgpkey.example.org/keys/joe";
    for to in ["/keys/joe", near, "HTTPS://OpenPGPkey.example.org/keys/joe#x"] {
        let mut web = web(&[(ADVANCED, moved(to)), (near, page(&joe()))]);
        assert!(ask_for("Joe.Doe@example.org", &mut web).unwrap().is_some(), "{to}");
    }
    for to in [
        "https://evil.org/k",
        "//evil.org/k",
        "http://openpgpkey.example.org/keys/joe",
        "https://openpgpkey.example.org:444/k",
        "https://openpgpkey.example.org@evil.org/",
        "https://example.org/k",
        "k",
        "",
    ] {
        let mut web = web(&[(ADVANCED, moved(to))]);
        assert_eq!(ask_for("Joe.Doe@example.org", &mut web), Err(Error::Refused("redirect")), "{to}");
        assert_eq!(web.asked.len(), 1, "{to}");
    }
    let mut round = web(&[(ADVANCED, moved(near)), (near, moved(near))]);
    assert_eq!(ask_for("Joe.Doe@example.org", &mut round), Err(Error::Refused("redirect")));
    assert_eq!(round.asked.len(), 3);
}

#[test]
fn only_a_key_with_the_address_is_taken_and_only_that_address_of_it() {
    let eve = FakeEngine::key(9, "Eve <eve@example.org>").cert.data;
    let mut wrong = web(&[(ADVANCED, page(&eve))]);
    assert_eq!(ask_for("Joe.Doe@example.org", &mut wrong), Err(Error::Refused("user-id")));
    let mut both = web(&[(ADVANCED, page(&[eve, joe()].concat()))]);
    let got = ask_for("Joe.Doe@example.org", &mut both).unwrap().unwrap();
    assert_eq!(got.user_ids, ["Joe <joe.doe@example.org>"]);
}

#[test]
fn an_answer_above_the_cap_is_refused() {
    let mut web = web(&[(ADVANCED, page(&vec![0xff; 256 * 1024 + 1]))]);
    assert!(matches!(ask_for("Joe.Doe@example.org", &mut web), Err(Error::TooLarge { what: "wkd-answer", .. })));
}
